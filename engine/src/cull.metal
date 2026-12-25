#include <metal_stdlib>
using namespace metal;

// Sodium's chunk vertex is five words: position (two), color, texture, light. Shader packs add more after that.
// Four in a row make a face, 32 faces make a cluster.
struct Box { packed_float3 lo; uint a; packed_float3 hi; uint b; };
// Shader packs keep a camera per shader. `camera` is which pair of matrices to use.
// Faces can start at any vertex, not just every fourth. Each start in use has clusters of its own, one set after the other.
struct Group { packed_float3 at; uint camera, clusters, starts; device const Box *boxes; device const uint2 *small; device atomic_uint *seen; };
struct Job { uint group, cluster, mask; };
struct Args { uint count, instances, first; int base; uint base_instance; };
struct Params { float2 screen; uint jobs, groups, block; float slack; };
struct View { float4x4 m; float2 screen; float slack; };

constant uint FACES = 32;

static float3 place(device const uint *v) {
    uint2 p = uint2(v[0], v[1]);
    uint3 s = uint3(0, 10, 20);
    float3 at = float3((((uint3(p.x) >> s) & 1023) << 10) | ((uint3(p.y) >> s) & 1023)) * (32.0 / 1048576.0) - 8.0;
    uint id = v[4] >> 24;
    return at + float3((id >> 5) & 7, id & 3, (id >> 2) & 7) * 16.0;
}

// ---- the box around each cluster, redone only when its vertices change

static uint2 pack(uint3 l, uint3 h) {
    return uint2(l.x | l.y << 8 | l.z << 16 | h.x << 24, h.y | h.z << 8);
}

// `words` is the size of a vertex, and `id` is where in it the pack's number for the block is, or 0. Packs only move
// blocks they gave a number to, like leaves in the wind, and `sway` is how far.
struct Range { uint vertices, words, id, clusters, starts; float sway; };
static float give(device const uint *v, constant Range &r) {
    return r.id && v[r.id] >> 1 ? r.sway : 0.0;
}
kernel void build_boxes(device const uint *v [[buffer(0)]], device Box *boxes [[buffer(1)]], constant Range &r [[buffer(2)]], device uint2 *small [[buffer(3)]],
                        constant uint *todo [[buffer(4)]], uint i [[thread_position_in_grid]]) {
    uint c = todo[i], from = c % r.clusters * FACES * 4 + (r.starts >> (c / r.clusters * 2) & 3);
    uint faces = min(FACES, (max(r.vertices, from) - from) / 4);
    float3 lo = float3(INFINITY), hi = float3(-INFINITY);
    for (uint k = from; k < from + faces * 4; k++) {
        device const uint *one = v + k * r.words;
        float3 p = place(one);
        float g = give(one, r);
        lo = min(lo, p - g);
        hi = max(hi, p + g);
    }
    boxes[c].lo = lo;
    boxes[c].hi = hi;
    // And one box per face, in 255ths of the cluster's, rounded outwards. 8 bytes instead of the 80 its vertices take.
    float3 scale = 255.0 / max(hi - lo, 1e-6);
    for (uint f = 0; f < faces; f++) {
        float3 a = INFINITY, b = -INFINITY;
        for (uint k = 0; k < 4; k++) {
            device const uint *one = v + (from + f * 4 + k) * r.words;
            float3 p = place(one);
            float g = give(one, r);
            a = min(a, p - g);
            b = max(b, p + g);
        }
        uint3 l = uint3(clamp(floor((a - lo) * scale - 0.01), 0.0, 255.0)), h = uint3(clamp(ceil((b - lo) * scale + 0.01), 0.0, 255.0));
        small[c * FACES + f] = pack(l, h);
    }
}

// ---- shrinking the depth. It is reversed in this game: 1 is near, 0 is far, so farthest means smallest.

// Four gathers read all 16 texels. Past the edge they repeat the last one, which changes nothing.
constexpr sampler nearby(coord::normalized, address::clamp_to_edge, filter::nearest);

template <typename T> static float farthest(T src, uint2 id) {
    float2 one = 1.0 / float2(src.get_width(), src.get_height()), at = float2(id * 4);
    float4 a = src.gather(nearby, (at + float2(1, 1)) * one), b = src.gather(nearby, (at + float2(3, 1)) * one);
    float4 c = src.gather(nearby, (at + float2(1, 3)) * one), d = src.gather(nearby, (at + float2(3, 3)) * one);
    float4 m = min(min(a, b), min(c, d));
    return min(min(m.x, m.y), min(m.z, m.w));
}
kernel void shrink_depth(depth2d<float> src [[texture(0)]], texture2d<float, access::write> dst [[texture(1)]], uint2 id [[thread_position_in_grid]]) {
    dst.write(float4(farthest(src, id)), id);
}
kernel void shrink(texture2d<float> src [[texture(0)]], texture2d<float, access::write> dst [[texture(1)]], uint2 id [[thread_position_in_grid]]) {
    dst.write(float4(farthest(src, id)), id);
}

// ---- what is on screen

struct Span {
    float3 lo = float3(INFINITY), hi = float3(-INFINITY);
    bool cut = false;
    float2 add(float4 c, float2 screen) {
        // Too close to the camera plane to divide by: treat as visible.
        if (c.w < 0.02) {
            cut = true;
            return 0.0;
        }
        float3 n = c.xyz / c.w;
        n.xy = (n.xy * 0.5 + 0.5) * screen;
        lo = min(lo, n);
        hi = max(hi, n);
        return n.xy;
    }
};

static Span span_of(float3 lo, float3 d, thread const View &w) {
    Span s;
    float4 base = w.m * float4(lo, 1.0), x = w.m[0] * d.x, y = w.m[1] * d.y, z = w.m[2] * d.z;
    for (uint i = 0; i < 8; i++) s.add(base + (i & 1 ? x : 0.0) + (i & 2 ? y : 0.0) + (i & 4 ? z : 0.0), w.screen);
    return s;
}

static Span span_of(device const Box &b, float3 at, thread const View &w) {
    return span_of(at + float3(b.lo), float3(b.hi) - float3(b.lo), w);
}

// A packed box inside a cluster's box.
static Span span_of(device const Box &b, uint2 q, float3 at, thread const View &w) {
    float3 lo = float3(b.lo), step = (float3(b.hi) - lo) / 255.0;
    float3 from = float3(q.x & 255, q.x >> 8 & 255, q.x >> 16 & 255), to = float3(q.x >> 24, q.y & 255, q.y >> 8 & 255);
    return span_of(at + lo + from * step, (to - from) * step, w);
}

// The pixels whose centers a shape could cover. Empty when to < from.
static bool pixels(thread const Span &s, thread const View &w, thread uint2 &from, thread uint2 &to) {
    float slack = w.slack;
    float2 screen = w.screen;
    float2 a = max(ceil(s.lo.xy - 0.5 - slack), 0.0), b = min(floor(s.hi.xy - 0.5 + slack), screen - 1.0);
    if (any(b < a)) return false;
    from = uint2(a);
    to = uint2(b);
    return true;
}

static bool shown(thread const Span &s, thread const View &w, depth2d<float> full, array<texture2d<float>, 3> small) {
    if (s.cut) return true;
    uint2 from, to;
    if (!pixels(s, w, from, to)) return false;
    // A hair closer than it is, so a face never loses to rounding against its own depth or a twin's.
    float near = s.hi.z * 1.00002;
    uint across = max(to.x - from.x, to.y - from.y) + 1;
    if (across <= 8) {
        // Most hidden things are far behind what covers them, and the shrunken depth settles that in a few reads.
        uint2 a = from >> 2, b = to >> 2;
        bool maybe = false;
        for (uint y = a.y; y <= b.y && !maybe; y++)
            for (uint x = a.x; x <= b.x && !maybe; x++) maybe = near >= small[0].read(uint2(x, y)).x;
        if (!maybe) return false;
        for (uint y = from.y; y <= to.y; y++)
            for (uint x = from.x; x <= to.x; x++)
                if (near >= full.read(uint2(x, y))) return true;
        return false;
    }
    uint level = across <= 40 ? 0 : across <= 160 ? 1 : 2;
    from >>= 2 + level * 2;
    to >>= 2 + level * 2;
    for (uint y = from.y; y <= to.y; y++)
        for (uint x = from.x; x <= to.x; x++)
            if (near >= small[level].read(uint2(x, y)).x) return true;
    return false;
}

// ---- first pick: whatever was visible last frame

kernel void pick_known(constant Job *jobs [[buffer(0)]], constant Group *groups [[buffer(1)]], constant float4x4 *m [[buffer(2)]],
                       constant Params &p [[buffer(3)]], device uint *masks [[buffer(4)]], uint i [[thread_position_in_grid]]) {
    constant Job &j = jobs[i];
    constant Group &g = groups[j.group];
    uint known = j.mask & atomic_load_explicit(&g.seen[j.cluster], memory_order_relaxed);
    if (known) {
        View w = { m[g.camera * 2] * m[g.camera * 2 + 1], p.screen, p.slack };
        Span s = span_of(g.boxes[j.cluster], float3(g.at), w);
        uint2 a, b;
        if (!s.cut && !pixels(s, w, a, b)) known = 0;
    }
    masks[i] = known;
}

// ---- second pick: every cluster, then every face of the clusters left, against the depth of the first

// Launching many small thread groups is slow, so each takes a pack of clusters.
constant uint PACK = 16;
struct Alive { atomic_uint packs; uint one, more; atomic_uint count; uint list[1]; };

kernel void pick_clusters(constant Job *jobs [[buffer(0)]], constant Group *groups [[buffer(1)]], constant float4x4 *m [[buffer(2)]],
                          constant Params &p [[buffer(3)]], device uint *masks [[buffer(4)]], device Alive &alive [[buffer(8)]],
                          depth2d<float> full [[texture(0)]], array<texture2d<float>, 3> small [[texture(1)]], uint i [[thread_position_in_grid]]) {
    constant Job &j = jobs[i];
    constant Group &g = groups[j.group];
    View w = { m[g.camera * 2] * m[g.camera * 2 + 1], p.screen, p.slack };
    if (shown(span_of(g.boxes[j.cluster], float3(g.at), w), w, full, small)) {
        uint at = atomic_fetch_add_explicit(&alive.count, 1, memory_order_relaxed);
        alive.list[at] = i;
        if (at % PACK == 0) atomic_fetch_add_explicit(&alive.packs, 1, memory_order_relaxed);
    } else {
        // Two draws can share a cluster, so only touch this draw's faces.
        atomic_fetch_and_explicit(&g.seen[j.cluster], ~j.mask, memory_order_relaxed);
        masks[i] = 0;
    }
}

// 32 threads run side by side as one cluster, one thread per face.
kernel void pick_faces(constant Job *jobs [[buffer(0)]], constant Group *groups [[buffer(1)]], constant float4x4 *m [[buffer(2)]],
                       constant Params &p [[buffer(3)]], device uint *masks [[buffer(4)]], device const uint *alive [[buffer(8)]],
                       depth2d<float> full [[texture(0)]], array<texture2d<float>, 3> small [[texture(1)]],
                       uint pack [[threadgroup_position_in_grid]], uint side [[simdgroup_index_in_threadgroup]], uint f [[thread_index_in_simdgroup]]) {
    uint n = pack * PACK + side;
    if (n >= alive[3]) return;
    uint i = alive[4 + n];
    constant Job &j = jobs[i];
    constant Group &g = groups[j.group];
    uint mine = 0;
    if (j.mask >> f & 1) {
        View w = { m[g.camera * 2] * m[g.camera * 2 + 1], p.screen, p.slack };
        // Checking the real vertices after this would skip a few more faces, but costs more than drawing them.
        if (shown(span_of(g.boxes[j.cluster], g.small[j.cluster * FACES + f], float3(g.at), w), w, full, small)) mine = 1u << f;
    }
    uint show = simd_or(mine);
    if (f == 0) {
        atomic_fetch_and_explicit(&g.seen[j.cluster], ~j.mask | show, memory_order_relaxed);
        if (show) atomic_fetch_or_explicit(&g.seen[j.cluster], show, memory_order_relaxed);
        masks[i] = show & ~masks[i];
    }
}

// ---- turning the picks into one tight index list, in the original order

kernel void add_up(device const uint *masks [[buffer(4)]], constant Params &p [[buffer(3)]], device uint *sums [[buffer(5)]], uint b [[thread_position_in_grid]]) {
    uint n = 0;
    for (uint i = b * p.block; i < min((b + 1) * p.block, p.jobs); i++) n += popcount(masks[i]);
    sums[b + 1] = n;
}
// Running totals over all blocks at once: within 32 threads, then across those rows. sums[0] is where the list has got to so far.
kernel void line_up(device uint *sums [[buffer(5)]], constant Params &p [[buffer(3)]], uint i [[thread_index_in_threadgroup]],
                    uint row [[simdgroup_index_in_threadgroup]], uint lane [[thread_index_in_simdgroup]], threadgroup uint *rows [[threadgroup(0)]]) {
    uint blocks = (p.jobs + p.block - 1) / p.block, start = sums[0];
    uint n = i < blocks ? sums[i + 1] : 0, before = simd_prefix_exclusive_sum(n), total = simd_sum(n);
    if (lane == 0) rows[row] = total;
    threadgroup_barrier(mem_flags::mem_threadgroup);
    uint above = 0;
    for (uint r = 0; r < row; r++) above += rows[r];
    if (i < blocks) sums[i + 1] = start + above + before;
    threadgroup_barrier(mem_flags::mem_device);
    if (i == 0) {
        for (uint r = 0; r < 32; r++) start += rows[r];
        sums[0] = start;
    }
}
kernel void write_list(constant Job *jobs [[buffer(0)]], constant Group *groups [[buffer(1)]], constant Params &p [[buffer(3)]], device const uint *masks [[buffer(4)]], device const uint *sums [[buffer(5)]],
                       device uint *out [[buffer(6)]], device Args *args [[buffer(7)]], uint i [[thread_position_in_grid]]) {
    uint at = sums[i / p.block + 1];
    for (uint k = i / p.block * p.block; k < i; k++) at += popcount(masks[k]);
    uint g = jobs[i].group, mask = masks[i];
    if (i == 0 || jobs[i - 1].group != g) args[g].first = at * 6;
    if (i + 1 == p.jobs || jobs[i + 1].group != g) args[g].count = (at + popcount(mask)) * 6;
    uint all = groups[g].clusters, c = jobs[i].cluster;
    uint v = c % all * FACES * 4 + (groups[g].starts >> (c / all * 2) & 3);
    for (; mask; mask &= mask - 1, at++) {
        uint f = v + ctz(mask) * 4;
        device uint *o = out + at * 6;
        o[0] = f; o[1] = f + 1; o[2] = f + 2; o[3] = f + 2; o[4] = f + 3; o[5] = f;
    }
}
kernel void finish_args(device Args *args [[buffer(7)]], uint g [[thread_position_in_grid]]) {
    args[g].count -= args[g].first;
    args[g].instances = 1;
    args[g].base = 0;
    args[g].base_instance = 0;
}

// ---- things drawn after the solid blocks: water, glass and clouds
//
// These are cheap to draw and mostly really visible, so testing them face by face costs more than it saves. What pays
// is dropping whole draws: a chunk's water behind a hill, or every cloud while in a cave. Their order never changes.

constant uint SHORTS = 1;
struct LateGroup { packed_float3 at; uint kind; device const Box *boxes; device const uint *index; };
// 32 faces of a draw to look over, and one of the clusters the draw is made of.
struct LateJob { uint group, draw, first, base, n, faces, cluster; };

kernel void pick_late(constant LateJob *jobs [[buffer(0)]], constant LateGroup *groups [[buffer(1)]], constant float4x4 *m [[buffer(2)]],
                      constant Params &p [[buffer(3)]], device Args *args [[buffer(7)]],
                      depth2d<float> full [[texture(0)]], array<texture2d<float>, 3> small [[texture(1)]],
                      uint pack [[threadgroup_position_in_grid]], uint side [[simdgroup_index_in_threadgroup]], uint f [[thread_index_in_simdgroup]]) {
    uint i = pack * PACK + side;
    if (i >= p.jobs) return;
    constant LateJob &j = jobs[i];
    constant LateGroup &g = groups[j.group];
    // The clusters only stand for the draw if it uses exactly the faces that start at its base. Make sure of it.
    bool strange = false;
    if (f < j.n) {
        uint k = j.first + f * 6, v = g.kind & SHORTS ? uint(((device const ushort *)g.index)[k]) : g.index[k];
        strange = v / 4 >= j.faces;
    }
    bool show = simd_any(strange);
    if (f == 0) {
        if (!show) {
            View w = { m[0] * m[1], p.screen, p.slack };
            show = shown(span_of(g.boxes[j.cluster], float3(g.at), w), w, full, small);
        }
        // Several jobs may say yes, always with the same number.
        if (show) args[j.draw].count = j.faces * 6;
    }
}

// One thread per block of 64 by 64 pixels. No cloud is closer than the height between the camera and their layer, so
// where everything on screen is closer than that, there is no cloud to see.
struct CloudInfo { float4 color; float3 offset, cell; };
struct Sky { uint draw, count; float2 screen; };
kernel void pick_clouds(device const CloudInfo &info [[buffer(0)]], device const float4x4 &lens [[buffer(1)]], constant Sky &sky [[buffer(3)]],
                        device Args *args [[buffer(7)]], texture2d<float> far [[texture(0)]], uint2 id [[thread_position_in_grid]]) {
    float low = info.offset.y, high = low + info.cell.y;
    // One block of slack, for the bobbing of the view.
    float away = max(low, -high) - 1.0;
    // Anything but a plain perspective is not worth reasoning about.
    bool plain = lens[0][1] == 0 && lens[1][0] == 0 && lens[0][3] == 0 && lens[1][3] == 0 && lens[2][3] == -1 && lens[3][3] == 0 && lens[3][2] > 0;
    if (away > 0 && plain) {
        float2 a = float2(id * 64) / sky.screen * 2 - 1, b = min(float2((id + 1) * 64) / sky.screen * 2 - 1, 1.0);
        float2 middle = float2(lens[2][0], lens[2][1]), side = max(abs(a + middle), abs(b + middle)) / float2(lens[0][0], abs(lens[1][1]));
        // The least depth a cloud can have here, and how near the depth buffer would call that.
        float z = away / length(float3(side, 1.0));
        float near = (lens[3][2] - lens[2][2] * z) / z;
        if (near * 1.00002 < far.read(id).x) return;
    }
    args[sky.draw].count = sky.count;
}
