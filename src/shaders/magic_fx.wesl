import bevy_pbr::render::{
    forward_io::{Vertex, VertexOutput, FragmentOutput, decompress_vertex},
    mesh_functions,
    mesh_view_bindings::view,
    pbr_types::STANDARD_MATERIAL_FLAGS_UNLIT_BIT,
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{alpha_discard, apply_pbr_lighting, main_pass_post_lighting_processing},
    view_transformations::{position_world_to_clip, depth_ndc_to_view_z},
};
@if(SKINNED)
import bevy_pbr::render::skinning;
@if(MORPH_TARGETS)
import bevy_pbr::render::{mesh_bindings::mesh, morph};
@if(VISIBILITY_RANGE_DITHER)
import bevy_pbr::render::pbr_functions::visibility_range_dither;
@if(DEPTH_PREPASS && !(WEBGL2 && MULTISAMPLED))
import bevy_pbr::prepass::utils::prepass_depth;
@if(VIEW_TRANSMISSION_TEXTURE)
import bevy_pbr::{
    render::mesh_view_bindings::view_transmission_texture,
    transmission::fetch_transmissive_background_non_rough,
};

struct MagicFxMaterialUniforms {
    distortion_speed: vec2<f32>,
    scroll_repeats: vec2<f32>,
    scroll_speed: vec2<f32>,
    distortion_amount: f32,
    distortion_cutoff: f32,
    depth_cutoff_offset: f32,
    animation_frame_dimension: vec2<f32>,
    current_animation_frame_index: u32,
    uv_scale_factor: vec2<f32>,
    tint_color: vec4<f32>,
    fresnel_power: f32,
    use_masking_texture: u32,
    animate_masking_texture: u32,
    local_time: f32,
    dissolve: f32,
    displacement: f32,
    emissive_intensity: f32,
    screen_distortion: f32,
    noise_strength: f32,
    edge_width: f32,
    radial_uv: u32,
    use_color_ramp: u32,
    noise_scale: vec2<f32>,
    noise_speed: vec2<f32>,
    detail_scale: vec2<f32>,
    detail_speed: vec2<f32>,
    edge_color: vec4<f32>,
    color_ramp: array<vec4<f32>, 3>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> fx: MagicFxMaterialUniforms;
@group(constants::MATERIAL_BIND_GROUP) @binding(101) var base_color_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(102) var base_color_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(103) var masking_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(104) var masking_sampler: sampler;

fn cell_hash(cell: vec2<f32>) -> f32 {
    let p = fract(cell.xyx * vec3(0.1031, 0.1030, 0.0973));
    let q = p + dot(p, p.yzx + 33.33);
    return fract((q.x + q.y) * q.z);
}

fn value_noise(point: vec2<f32>, period: f32) -> f32 {
    let cell = floor(point);
    let f = fract(point);
    let t = f * f * (3.0 - 2.0 * f);
    var x = cell.x + vec2(0.0, 1.0);
    if period > 0.0 {
        // Wrap both lattice corners around the polar seam, even on negative scroll.
        x -= floor(x / period) * period;
    }
    let a = mix(cell_hash(vec2(x.x, cell.y)), cell_hash(vec2(x.y, cell.y)), t.x);
    let b = mix(cell_hash(vec2(x.x, cell.y + 1.0)), cell_hash(vec2(x.y, cell.y + 1.0)), t.x);
    return mix(a, b, t.y);
}

fn scrolling_noise(uv: vec2<f32>, scale: vec2<f32>, speed: vec2<f32>) -> f32 {
    let period = select(0.0, max(round(scale.x), 1.0), fx.radial_uv != 0u);
    let cells = vec2(select(scale.x, period, period > 0.0), scale.y);
    return value_noise(uv * cells + fx.local_time * speed, period);
}

@vertex
fn vertex(input: Vertex) -> VertexOutput {
    var v = decompress_vertex(input, input.instance_index);
    @if(MORPH_TARGETS) {
        let vertex_index = v.index - mesh[input.instance_index].first_vertex_index;
        let descriptor = mesh[input.instance_index].morph_descriptor_index;
        let count = morph::layer_count(descriptor);
        for (var i = 0u; i < count; i++) {
            let weight = morph::weight_at(i, descriptor);
            if weight == 0.0 { continue; }
            v.position += weight * morph::morph_position(vertex_index, i, descriptor);
            @if(VERTEX_NORMALS)
            v.normal += weight * morph::morph_normal(vertex_index, i, descriptor);
            @if(VERTEX_TANGENTS)
            v.tangent += vec4(weight * morph::morph_tangent(vertex_index, i, descriptor), 0.0);
        }
    }
    @if(VERTEX_NORMALS)
    if fx.displacement != 0.0 {
        // Use local position, not UVs: coincident vertices on a UV seam must stay together.
        let surface = v.position.xy + v.position.z * vec2(0.41, 0.73);
        let wave = value_noise(surface * fx.noise_scale + fx.local_time * fx.noise_speed, 0.0);
        v.position += v.normal * (2.0 * wave - 1.0) * fx.displacement;
    }

    var out: VertexOutput;
    @if(SKINNED)
    let model = skinning::skin_model(v.joint_indices, v.joint_weights, input.instance_index);
    @else
    let model = mesh_functions::get_world_from_local(input.instance_index);
    out.world_position = mesh_functions::mesh_position_local_to_world(model, vec4(v.position, 1.0));
    out.position = position_world_to_clip(out.world_position.xyz);
    @if(VERTEX_NORMALS && SKINNED)
    out.world_normal = skinning::skin_normals(model, v.normal);
    @elif(VERTEX_NORMALS)
    out.world_normal = mesh_functions::mesh_normal_local_to_world(v.normal, input.instance_index);
    @else
    out.world_normal = mesh_functions::mesh_normal_local_to_world(vec3(0.0, 0.0, 1.0), input.instance_index);
    @if(VERTEX_UVS_A)
    out.uv = v.uv;
    @if(VERTEX_UVS_B)
    out.uv_b = v.uv_b;
    @if(VERTEX_TANGENTS)
    out.world_tangent = mesh_functions::mesh_tangent_local_to_world(model, v.tangent, input.instance_index);
    @if(VERTEX_COLORS)
    out.color = v.color;
    @if(VERTEX_OUTPUT_INSTANCE_INDEX)
    out.instance_index = input.instance_index;
    @if(VISIBILITY_RANGE_DITHER)
    out.visibility_range_dither = mesh_functions::get_visibility_range_dither_level(input.instance_index, model[3]);
    return out;
}

fn effect_uv(uv: vec2<f32>) -> vec2<f32> {
    if fx.radial_uv == 0u { return uv; }
    let p = uv - 0.5;
    let radius = length(p);
    if radius == 0.0 { return vec2(0.0); }
    return vec2(atan2(p.y, p.x) / 6.2831853 + 0.5, 2.0 * radius);
}

fn texture_uv(uv: vec2<f32>, offset: vec2<f32>) -> vec2<f32> {
    let grid = max(vec2<u32>(fx.animation_frame_dimension), vec2(1u));
    if any(grid > vec2(1u)) {
        let i = fx.current_animation_frame_index;
        let frame = vec2<f32>(f32(i % grid.x), f32((i / grid.x) % grid.y));
        // Keep linear filtering and distortion inside the selected frame.
        let inset = min(0.5 * vec2<f32>(grid) / vec2<f32>(textureDimensions(base_color_texture)), vec2(0.5));
        return (frame + clamp(uv + offset, inset, 1.0 - inset)) / vec2<f32>(grid);
    }
    let scale = select(fx.uv_scale_factor, vec2(1.0), fx.uv_scale_factor == vec2(0.0));
    return fract((uv / scale + fx.local_time * fx.scroll_speed) * fx.scroll_repeats + offset);
}

@fragment
fn fragment(input: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    @if(VISIBILITY_RANGE_DITHER)
    visibility_range_dither(input.position, input.visibility_range_dither);
    @if(VERTEX_UVS_A)
    let original_uv = input.uv;
    @elif(VERTEX_UVS_B)
    let original_uv = input.uv_b;
    @else
    let original_uv = input.world_position.xy;
    let uv = effect_uv(original_uv);
    var offset = vec2(0.0);
    if fx.distortion_amount != 0.0 && fx.distortion_cutoff > 0.0 {
        let phase = fx.local_time * fx.distortion_speed + 2.0 * uv;
        offset = (vec2(sin(phase.x), cos(phase.y)) * fx.distortion_amount) % vec2(fx.distortion_cutoff);
    }
    let texel = textureSample(base_color_texture, base_color_sampler, texture_uv(uv, offset));
    var pbr = pbr_input_from_standard_material(input, is_front);
    // StandardMaterial requests the scene copy, but this shader supplies its own refraction.
    pbr.material.specular_transmission = 0.0;
    var layers = vec2(0.5);
    if fx.noise_strength > 0.0 || fx.dissolve > 0.0 || fx.use_color_ramp != 0u || fx.screen_distortion != 0.0 {
        layers = vec2(
            scrolling_noise(uv, fx.noise_scale, fx.noise_speed),
            scrolling_noise(uv, fx.detail_scale, fx.detail_speed),
        );
    }
    let field = dot(layers, vec2(0.65, 0.35));
    let strength = saturate(fx.noise_strength);
    var modulation = texel * vec4(vec3(mix(1.0, 2.0 * field, strength)), mix(1.0, field, strength));
    if fx.use_color_ramp != 0u {
        let low = mix(fx.color_ramp[0], fx.color_ramp[1], saturate(2.0 * field));
        modulation *= mix(low, fx.color_ramp[2], saturate(2.0 * field - 1.0));
    }
    var edge = 0.0;
    if fx.dissolve > 0.0 {
        let remaining = field - fx.dissolve;
        if remaining <= 0.0 { discard; }
        if fx.edge_width > 0.0 {
            edge = 1.0 - smoothstep(0.0, fx.edge_width, remaining);
        }
    }

    pbr.material.base_color *= modulation;
    pbr.material.emissive *= vec4(modulation.rgb * fx.emissive_intensity, 1.0);
    pbr.material.base_color = alpha_discard(pbr.material.flags, pbr.material.alpha_cutoff, pbr.material.base_color);
    var color = pbr.material.base_color;
    if (pbr.material.flags & STANDARD_MATERIAL_FLAGS_UNLIT_BIT) == 0u {
        color = apply_pbr_lighting(pbr);
    } else {
        color = vec4(color.rgb * fx.emissive_intensity, color.a);
    }

    @if(VIEW_TRANSMISSION_TEXTURE)
    if fx.screen_distortion != 0.0 {
        let pixels = fx.screen_distortion * view.viewport.w;
        let displaced = input.position.xy + (2.0 * layers - 1.0) * pixels;
        let bounded = clamp(displaced, view.viewport.xy + 0.5, view.viewport.xy + view.viewport.zw - 0.5);
        let screen_uv = bounded / vec2<f32>(textureDimensions(view_transmission_texture));
        // Bevy rejects foreground occluders and undoes in-shader tonemapping when needed.
        let scene = fetch_transmissive_background_non_rough(screen_uv, input.position.xyz);
        let refraction = saturate(abs(pixels)) * scene.a;
        color = vec4(mix(color.rgb, scene.rgb * color.rgb, refraction), color.a);
    }

    color = vec4(color.rgb + fx.edge_color.rgb * fx.edge_color.a * edge, color.a);
    color *= fx.tint_color;
    color.a *= fx.tint_color.a; // Preserve the original quadratic tint fade.
    if fx.fresnel_power > 0.01 {
        let facing = dot(normalize(input.world_normal), pbr.V);
        color.a *= saturate(0.4 * pow(max(0.0, 1.0 - facing), fx.fresnel_power));
    }
    if fx.use_masking_texture != 0u {
        var mask_uv = original_uv;
        if fx.animate_masking_texture != 0u { mask_uv = texture_uv(uv, vec2(0.0)); }
        color.a *= textureSample(masking_texture, masking_sampler, mask_uv).r;
    }
    @if(DEPTH_PREPASS && !(WEBGL2 && MULTISAMPLED))
    if fx.depth_cutoff_offset > 0.0 {
        let scene_depth = prepass_depth(input.position, 0u);
        // Reverse-Z clears to zero, which is at infinity for perspective cameras.
        if scene_depth > 0.0 {
            let gap = depth_ndc_to_view_z(input.position.z) - depth_ndc_to_view_z(scene_depth);
            color.a *= smoothstep(0.0, fx.depth_cutoff_offset, gap);
        }
    }
    // Additive and multiply premultiplication must see the final alpha, even when unlit.
    var out: FragmentOutput;
    out.color = main_pass_post_lighting_processing(pbr, color);
    return out;
}
