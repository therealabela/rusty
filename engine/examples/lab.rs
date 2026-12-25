//! lab CAPTURE VARIANT...: times each variant of a captured frame, taking turns so heat affects all of them alike.
use rusty::capture::{edit_draws, edit_indexed, Replay};

fn rewrite(name: &str, v: &str, f: &str) -> (String, String) {
    let (mut v, mut f) = (v.to_string(), f.to_string());
    if name.split('+').any(|p| p == "bend") && v.contains("of_RegionOffset") {
        // A pack that curves the world. The culler has to notice and leave it alone.
        let at = ".of_ModelViewProjectionMatrix * _350;";
        println!("bend: {}", v.matches(at).count());
        v = v.replace(at, ".of_ModelViewProjectionMatrix * (_350 - float4(0.0, dot(_350.xz, _350.xz) * 0.0005, 0.0, 0.0));");
    }
    if let Some(d) = std::env::var_os("ALLSHADERS") {
        for (t, kind) in [(&v, "vert"), (&f, "frag")] {
            std::fs::write(std::path::Path::new(&d).join(format!("{}-{}.{kind}.metal", v.len(), f.len())), t).unwrap();
        }
    }
    if !v.contains("u_SectionTimeInfo") {
        return (v, f);
    }
    if let Some(d) = std::env::var_os("SHADERS") {
        // Tell the solid, cutout and translucent versions apart by their length.
        std::fs::write(std::path::Path::new(&d).join(format!("terrain-{}.frag.metal", f.len())), &f).unwrap();
        std::fs::write(std::path::Path::new(&d).join(format!("terrain-{}.vert.metal", v.len())), &v).unwrap();
    }
    for part in name.split('+') {
        let before = (v.clone(), f.clone());
        match part {
            "base" | "nocull" | "tiny" | "halfdraws" | "halftris" | "nowater" | "noclouds" | "anyfog" | "allwater" | "allclouds" | "always" | "bend" => {}
            // What does the light map lookup cost?
            "nolight" => v = v.replace("u_LightTex.sample(u_LightTexSmplr, _vert_tex_light_coord, level(0.0))", "_vert_tex_light_coord.xyxy"),
            "nofade" => v = v.replace("u_SectionTimeInfo.read(uint(int((_174.u_RegionID * 256u) + uint(chunkId)))).x", "-1"),
            "half" => {
                v = v.replace("float4 v_Color [[user", "half4 v_Color [[user").replace("out.v_Color = _vert_color *", "out.v_Color = half4(_vert_color *").replace("level(0.0));", "level(0.0)));");
                f = f.replace("float4 v_Color [[user", "half4 v_Color [[user").replace("color *= in.v_Color", "color *= float4(in.v_Color)");
            }
            // Everything lands off screen: what is left is fetching, shading and culling.
            "clipped" => v = v.replace("    return out;\n}", "    out.gl_Position = float4(5, 5, 0.5, 1);\n    return out;\n}"),
            // No fetching or shading at all: only the fixed cost of draws, indices and triangles.
            "noop" => {
                let at = v.find("    float3 _vert_position;\n    float4 _vert_color;").unwrap();
                v.replace_range(at.., "    out.gl_Position = float4(5, 5, 0.5, 1);\n    return out;\n}\n");
            }
            // Fetch the vertex, but do almost no maths with it.
            "fetch" => {
                let at = v.find("    float3 _vert_position;\n    float4 _vert_color;").unwrap();
                v.replace_range(at.., "    out.gl_Position = float4(5.0 + float(in.a_Position.x & 1u) + in.a_Color.x + float(in.a_TexCoord.x & 1u) + float(in.a_LightAndData.x & 1u), 5, 0.5, 1);\n    return out;\n}\n");
            }
            // Every triangle collapses to a point on screen.
            "point" => v = v.replace("    return out;\n}", "    out.gl_Position = float4(0, 0, 0.5, 1);\n    return out;\n}"),
            // Let the GPU pick the mip itself instead of handing it the slopes.
            "autograd" => f = f.replace("gradient2d(du, dv)", "bias(0.0)").replace("gradient2d(param, param_1)", "bias(0.0)"),
            "flatpix" => f = f.replace("out.fragColor = _linearFog", "out.fragColor = float4(1); if (false) out.fragColor = _linearFog"),
            // The filter that is switched off, taken out for good.
            "norgss" => f = f.replace("_349.u_UseRGSS != 0u", "false").replace("_540.u_UseRGSS != 0u", "false").replace("_548.u_UseRGSS != 0u", "false"),
            // Sodium Extra's fog shape, decided ahead of time: 0 is the normal one.
            "shape0" | "shape1" | "shape2" | "shape3" => {
                let at = f.find("bool sodium_extra_is_shape_encoded(").expect("no Sodium Extra in this capture");
                let from = at + f[at..].find("    return ").unwrap();
                let to = from + f[from..].find(";\n").unwrap();
                f.replace_range(from..to, &format!("    return offset == {}.0", part[5..].parse::<u32>().unwrap() * 1048576));
            }
            // The extra fog distances, not even computed.
            "fewer" => {
                for name in ["out.v_PlanarDistance = ", "out.v_SodiumExtraCylindricalDistance = "] {
                    let from = v.find(name).unwrap();
                    let to = from + v[from..].find('\n').unwrap();
                    v.replace_range(from..to + 1, "");
                }
                for text in [&mut v, &mut f] {
                    let lines: Vec<&str> = text.lines().filter(|l| !(l.contains("[[user(") && (l.contains("v_PlanarDistance") || l.contains("v_SodiumExtraCylindricalDistance")))).collect();
                    *text = lines.join("\n").replace("in.v_PlanarDistance", "0.0").replace("in.v_SodiumExtraCylindricalDistance", "float2(0.0)") + "\n";
                }
            }
            "nofog" => f = f.replace("fogValue * fogColor.w", "0.0"),
            // One plain texture read, no sharpening maths.
            "plain" => f = f.replace("_546 = sampleNearest(u_BlockTex, u_BlockTexSmplr, param_2, param_3);", "_546 = u_BlockTex.sample(u_BlockTexSmplr, param_2);"),
            "mip0" => f = f.replace("gradient2d(du, dv)", "level(0.0)"),
            "halfpix" => f = f.replace("float4 color = _355;", "half4 color = half4(_355);").replace("color *= in.v_Color;", "color *= half4(in.v_Color);").replace("float4 param_4 = color;", "float4 param_4 = float4(color);"),
            p => panic!("no variant {p}"),
        }
        if !matches!(part, "base" | "nocull" | "tiny" | "halfdraws" | "halftris" | "nowater" | "noclouds" | "anyfog" | "allwater" | "allclouds" | "always") {
            println!("[lab] {part}: {}", if before == (v.clone(), f.clone()) { "DID NOTHING to a terrain shader" } else { "applied to a terrain shader" });
        }
    }
    (v, f)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let names = &args[1..];
    let mut lab = Replay::load(&args[0], names.len(), &|k, v, f| rewrite(&names[k], v, f));
    for (n, w) in names.iter().zip(&mut lab.words) {
        for part in n.split('+') {
            match part {
                "tiny" => edit_draws(w, &mut |d| d.iter_mut().for_each(|d| d[1] = 6)),
                "halftris" => edit_draws(w, &mut |d| d.iter_mut().for_each(|d| d[1] = (d[1] / 12).max(1) * 6)),
                "halfdraws" => edit_draws(w, &mut |d| d.iter_mut().skip(1).step_by(2).for_each(|d| d[1] = 0)),
                // Ceilings: what the frame would cost if these were free.
                "nowater" => edit_draws(w, &mut |d| if d.iter().any(|d| d[0] != 0) { d.iter_mut().for_each(|d| d[1] = 0) }),
                "noclouds" => edit_indexed(w, &mut |n| if *n > 10_000 { *n = 6 }),
                _ => {}
            }
        }
    }
    let mut spare = None;
    let mut set = |lab: &mut Replay, n: &str| {
        lab.engine.fog.wait = true;
        lab.engine.fog.off = n.contains("anyfog");
        if let Some(c) = &mut lab.engine.cull {
            (c.water, c.clouds) = (!n.contains("allwater"), !n.contains("allclouds"));
            c.late_tries = !n.contains("always");
        }
        if n.contains("nocull") == lab.engine.cull.is_some() {
            std::mem::swap(&mut spare, &mut lab.engine.cull);
        }
    };
    if std::env::var_os("RUSTY_PROFILE").is_some() {
        for (i, n) in names.iter().enumerate() {
            set(&mut lab, n);
            println!("== {n}");
            lab.time(i, if std::env::var("RUSTY_PROFILE").unwrap() == "probe" { 2 } else { 1000 });
            if let Some(c) = &lab.engine.cull {
                println!("water and cloud faces drawn, asked for: {:?}", c.late_score);
                println!("faces drawn, faces asked for: {:?}, planning {} us, clusters {:?}", c.score, c.plan_ns / 1000, c.clusters_seen);
            }
        }
        return;
    }
    let mut times = vec![vec![]; names.len()];
    let mut pictures = vec![];
    for i in 0..names.len() {
        set(&mut lab, &names[i]);
        lab.time(i, 60);
        pictures.push(lab.picture());
        if let Some(d) = std::env::var_os("PICS") {
            let p = pictures.last().unwrap();
            std::fs::write(std::path::Path::new(&d).join(format!("{}-{}x{}.bgra", names[i], p.0, p.1)), &p.2).unwrap();
        }
    }
    for _ in 0..9 {
        for (i, t) in times.iter_mut().enumerate() {
            set(&mut lab, &names[i]);
            lab.time(i, 8);
            t.push(lab.time(i, 100));
        }
    }
    for ((n, p), mut t) in names.iter().zip(&pictures).zip(times) {
        t.sort_by(f64::total_cmp);
        let off = p.2.chunks_exact(4).zip(pictures[0].2.chunks_exact(4)).filter(|(a, b)| a.iter().zip(*b).any(|(x, y)| x.abs_diff(*y) > 1)).count();
        println!("{n:<28} {:.3} ms  ({:.0} fps)   spread {:.3}..{:.3}   pixels off by more than 1: {off}", t[4], 1e3 / t[4], t[0], t[8]);
    }
}
