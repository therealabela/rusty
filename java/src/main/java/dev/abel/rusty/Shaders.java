package dev.abel.rusty;

import com.mojang.blaze3d.GpuFormat;
import com.mojang.blaze3d.pipeline.BindGroupLayout;
import com.mojang.blaze3d.pipeline.RenderPipeline;
import com.mojang.blaze3d.preprocessor.GlslPreprocessor;
import com.mojang.blaze3d.shaders.ShaderType;
import com.mojang.blaze3d.vertex.VertexFormat;
import com.mojang.blaze3d.vertex.VertexFormatElement;
import com.mojang.blaze3d.vulkan.VulkanConst;
import java.nio.ByteBuffer;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import net.minecraft.client.renderer.ShaderDefines;
import org.lwjgl.PointerBuffer;
import org.lwjgl.system.MemoryStack;
import org.lwjgl.system.MemoryUtil;
import org.lwjgl.util.shaderc.Shaderc;
import org.lwjgl.util.spvc.Spvc;
import org.lwjgl.util.spvc.SpvcMslResourceBinding;
import org.lwjgl.util.spvc.SpvcReflectedResource;

/** Minecraft writes its shaders in GLSL. This turns them into Metal's language, by way of SPIR-V. */
final class Shaders {
    static final int VERTEX_STAGE = 1 << 8, FRAGMENT_STAGE = 1 << 9;
    static final int KIND_BUFFER = 0, KIND_TEXTURE = 1, KIND_TEXEL = 2;
    /** Matches PUSH_SLOT in pipeline.rs. */
    private static final int PUSH_SLOT = 25;
    private static final int DECORATION_LOCATION = 30, DECORATION_BINDING = 33, DECORATION_SET = 34, DIM_BUFFER = 5;

    private final long compiler = Shaderc.shaderc_compiler_initialize();
    private final long options = Shaderc.shaderc_compile_options_initialize();
    private final ShaderDefines renames = ShaderDefines.builder().define("gl_VertexID", "gl_VertexIndex").define("gl_InstanceID", "gl_InstanceIndex").build();

    static final class Failure extends Exception {
        Failure(String message) {
            super(message);
        }
    }

    /** One thing a shader reads: a uniform block, a texture, or a buffer viewed as texels. */
    record Binding(String name, int kind, int texelFormat, int stages, int compares) {
    }

    record Attribute(int location, int slot, int offset, int format) {
    }

    record Linked(String vertex, String fragment, List<Binding> bindings, List<Attribute> attributes) {
    }

    Shaders() {
        Shaderc.shaderc_compile_options_set_target_env(this.options, Shaderc.shaderc_target_env_vulkan, Shaderc.shaderc_env_version_vulkan_1_2);
        Shaderc.shaderc_compile_options_set_auto_bind_uniforms(this.options, true);
        Shaderc.shaderc_compile_options_set_auto_map_locations(this.options, true);
        Shaderc.shaderc_compile_options_set_optimization_level(this.options, Shaderc.shaderc_optimization_level_zero);
        // Names are how uniforms get matched up, so they have to survive.
        Shaderc.shaderc_compile_options_set_generate_debug_info(this.options);
    }

    void close() {
        Shaderc.shaderc_compile_options_release(this.options);
        Shaderc.shaderc_compiler_release(this.compiler);
    }

    ByteBuffer toSpirv(String name, String source, ShaderType type) throws Failure {
        ByteBuffer src = MemoryUtil.memUTF8(GlslPreprocessor.injectDefines(source, this.renames), false);
        ByteBuffer file = MemoryUtil.memUTF8(name);
        ByteBuffer main = MemoryUtil.memUTF8("main");
        int kind = type == ShaderType.FRAGMENT ? Shaderc.shaderc_fragment_shader : Shaderc.shaderc_vertex_shader;
        long result = Shaderc.shaderc_compile_into_spv(this.compiler, src, kind, file, main, this.options);
        try {
            if (Shaderc.shaderc_result_get_compilation_status(result) != Shaderc.shaderc_compilation_status_success) {
                throw new Failure(Shaderc.shaderc_result_get_error_message(result));
            }
            ByteBuffer spirv = Shaderc.shaderc_result_get_bytes(result);
            ByteBuffer copy = MemoryUtil.memAlloc(spirv.remaining());
            MemoryUtil.memCopy(spirv, copy);
            return Packs.current().polish(name, copy);
        } finally {
            Shaderc.shaderc_result_release(result);
            MemoryUtil.memFree(main);
            MemoryUtil.memFree(file);
            MemoryUtil.memFree(src);
        }
    }

    /** One stage opened up for reading and renumbering. */
    private static final class Stage implements AutoCloseable {
        final boolean vertex;
        final long context;
        final long compiler;
        final Map<String, Integer> buffers = new java.util.LinkedHashMap<>();
        final Map<String, Integer> samplers = new java.util.LinkedHashMap<>();
        final Map<String, Integer> inputs = new java.util.LinkedHashMap<>();
        final Map<String, Integer> outputs = new java.util.LinkedHashMap<>();
        final Map<String, Boolean> texels = new HashMap<>();
        final Map<String, Boolean> compares = new HashMap<>();

        Stage(ByteBuffer spirv, boolean vertex) throws Failure {
            this.vertex = vertex;
            try (MemoryStack stack = MemoryStack.stackPush()) {
                PointerBuffer p = stack.mallocPointer(1);
                PointerBuffer n = stack.mallocPointer(1);
                check(0, Spvc.spvc_context_create(p), "context");
                this.context = p.get(0);
                check(this.context, Spvc.spvc_context_parse_spirv(this.context, spirv.asIntBuffer(), spirv.remaining() / 4, p), "parse");
                check(this.context, Spvc.spvc_context_create_compiler(this.context, Spvc.SPVC_BACKEND_MSL, p.get(0), Spvc.SPVC_CAPTURE_MODE_TAKE_OWNERSHIP, p), "compiler");
                this.compiler = p.get(0);
                // Only what the shader really uses. Packs declare every texture they know everywhere.
                check(this.context, Spvc.spvc_compiler_get_active_interface_variables(this.compiler, p), "find used variables");
                long used = p.get(0);
                check(this.context, Spvc.spvc_compiler_create_shader_resources_for_active_variables(this.compiler, p, used), "resources");
                long res = p.get(0);
                check(this.context, Spvc.spvc_compiler_set_enabled_interface_variables(this.compiler, used), "drop unused variables");
                this.list(res, Spvc.SPVC_RESOURCE_TYPE_UNIFORM_BUFFER, p, n, this.buffers);
                this.list(res, Spvc.SPVC_RESOURCE_TYPE_SAMPLED_IMAGE, p, n, this.samplers);
                this.list(res, Spvc.SPVC_RESOURCE_TYPE_STAGE_INPUT, p, n, this.inputs);
                this.list(res, Spvc.SPVC_RESOURCE_TYPE_STAGE_OUTPUT, p, n, this.outputs);
            }
        }

        private void list(long resources, int type, PointerBuffer p, PointerBuffer n, Map<String, Integer> out) throws Failure {
            check(this.context, Spvc.spvc_resources_get_resource_list_for_type(resources, type, p, n), "list");
            SpvcReflectedResource.Buffer all = SpvcReflectedResource.create(p.get(0), (int) n.get(0));
            for (SpvcReflectedResource r : all) {
                String name = r.nameString();
                out.put(name, r.id());
                if (type == Spvc.SPVC_RESOURCE_TYPE_SAMPLED_IMAGE) {
                    long image = Spvc.spvc_compiler_get_type_handle(this.compiler, r.type_id());
                    int dim = Spvc.spvc_type_get_image_dimension(image);
                    this.compares.put(name, Spvc.spvc_type_get_image_is_depth(image));
                    this.texels.put(name, dim == DIM_BUFFER);
                }
            }
        }

        void location(int id, int location) {
            Spvc.spvc_compiler_set_decoration(this.compiler, id, DECORATION_LOCATION, location);
        }

        void bind(int id, int slot) {
            Spvc.spvc_compiler_set_decoration(this.compiler, id, DECORATION_SET, 0);
            Spvc.spvc_compiler_set_decoration(this.compiler, id, DECORATION_BINDING, slot);
            this.map(0, slot, slot);
        }

        private void map(int set, int binding, int slot) {
            try (MemoryStack stack = MemoryStack.stackPush()) {
                SpvcMslResourceBinding b = SpvcMslResourceBinding.calloc(stack);
                Spvc.spvc_msl_resource_binding_init(b);
                b.stage(this.vertex ? 0 : 4).desc_set(set).binding(binding).msl_buffer(slot).msl_texture(slot).msl_sampler(slot);
                Spvc.spvc_compiler_msl_add_resource_binding(this.compiler, b);
            }
        }

        String toMetal() throws Failure {
            try (MemoryStack stack = MemoryStack.stackPush()) {
                PointerBuffer p = stack.mallocPointer(1);
                check(this.context, Spvc.spvc_compiler_create_compiler_options(this.compiler, p), "options");
                long o = p.get(0);
                Spvc.spvc_compiler_options_set_uint(o, Spvc.SPVC_COMPILER_OPTION_MSL_VERSION, 30000);
                Spvc.spvc_compiler_options_set_bool(o, Spvc.SPVC_COMPILER_OPTION_MSL_TEXTURE_BUFFER_NATIVE, true);
                // Rows are stored bottom first, like the game's other backends expect.
                Spvc.spvc_compiler_options_set_bool(o, Spvc.SPVC_COMPILER_OPTION_FLIP_VERTEX_Y, this.vertex);
                check(this.context, Spvc.spvc_compiler_install_compiler_options(this.compiler, o), "install options");
                this.map(Spvc.SPVC_MSL_PUSH_CONSTANT_DESC_SET, Spvc.SPVC_MSL_PUSH_CONSTANT_BINDING, PUSH_SLOT);
                check(this.context, Spvc.spvc_compiler_compile(this.compiler, p), "translate to Metal");
                return MemoryUtil.memUTF8(p.get(0));
            }
        }

        private static void check(long context, int result, String what) throws Failure {
            if (result != Spvc.SPVC_SUCCESS) {
                String why = context == 0 ? null : Spvc.spvc_context_get_last_error_string(context);
                throw new Failure("SPIRV-Cross could not " + what + ": " + why);
            }
        }

        @Override
        public void close() {
            Spvc.spvc_context_destroy(this.context);
        }
    }

    Linked link(RenderPipeline pipeline, ByteBuffer vertexSpirv, ByteBuffer fragmentSpirv) throws Failure {
        try (Stage v = new Stage(vertexSpirv, true); Stage f = new Stage(fragmentSpirv, false)) {
            // Vertex outputs get numbered, and fragment inputs take the number of the output with their name.
            Map<String, Integer> outputs = new HashMap<>();
            for (Map.Entry<String, Integer> e : v.outputs.entrySet()) {
                v.location(e.getValue(), outputs.size());
                outputs.put(e.getKey(), outputs.size());
            }
            for (Map.Entry<String, Integer> e : f.inputs.entrySet()) {
                Integer location = outputs.get(e.getKey());
                if (location == null) {
                    throw new Failure("the fragment shader wants " + e.getKey() + ", which the vertex shader does not give it");
                }
                f.location(e.getValue(), location);
            }

            List<Attribute> attributes = new ArrayList<>();
            java.util.Set<String> missing = new java.util.HashSet<>(v.inputs.keySet());
            VertexFormat[] formats = pipeline.getVertexFormatBindings();
            String previous = null;
            for (int slot = 0; slot < formats.length; slot++) {
                if (formats[slot] == null) {
                    continue;
                }
                for (VertexFormatElement element : formats[slot].getElements()) {
                    Integer id = v.inputs.get(element.name());
                    if (id == null) {
                        continue;
                    }
                    if (!element.name().equals(previous)) {
                        v.location(id, attributes.size());
                        missing.remove(element.name());
                    }
                    attributes.add(new Attribute(attributes.size(), slot, element.offset(), VulkanConst.toVk(element.format())));
                    previous = element.name();
                }
            }
            if (!missing.isEmpty()) {
                throw new Failure("the vertex shader wants inputs the mesh does not have: " + missing);
            }

            List<BindGroupLayout.UniformDescription> uniforms = BindGroupLayout.flattenUniforms(pipeline.getBindGroupLayouts());
            List<Binding> bindings = new ArrayList<>();
            java.util.Set<String> names = new java.util.LinkedHashSet<>();
            names.addAll(v.buffers.keySet());
            names.addAll(v.samplers.keySet());
            names.addAll(f.buffers.keySet());
            names.addAll(f.samplers.keySet());
            for (String name : names) {
                int slot = bindings.size();
                int stages = 0;
                int compares = 0;
                int kind = v.buffers.containsKey(name) || f.buffers.containsKey(name) ? KIND_BUFFER : KIND_TEXTURE;
                for (Stage s : new Stage[]{v, f}) {
                    Integer id = kind == KIND_BUFFER ? s.buffers.get(name) : s.samplers.get(name);
                    if (id != null) {
                        s.bind(id, slot);
                        stages |= s.vertex ? VERTEX_STAGE : FRAGMENT_STAGE;
                        if (kind != KIND_BUFFER && s.compares.get(name)) {
                            compares |= s.vertex ? VERTEX_STAGE : FRAGMENT_STAGE;
                        }
                        if (kind == KIND_TEXTURE && s.texels.get(name)) {
                            kind = KIND_TEXEL;
                        }
                    }
                }
                int texel = 0;
                if (kind == KIND_TEXEL) {
                    GpuFormat format = uniforms.stream().filter(u -> u.name().equals(name)).findFirst()
                        .orElseThrow(() -> new Failure("nothing describes the texel buffer " + name)).gpuFormat();
                    texel = VulkanConst.toVk(format) | format.blockSize() << 16;
                }
                bindings.add(new Binding(name, kind, texel, stages, compares));
            }
            return new Linked(v.toMetal(), f.toMetal(), bindings, attributes);
        }
    }
}
