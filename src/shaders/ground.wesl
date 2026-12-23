// Paints a shape onto the scene inside a box, from the depth prepass.
import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    mesh_functions::get_world_from_local,
    mesh_view_bindings::view,
    view_transformations::{frag_coord_to_ndc, position_ndc_to_world},
};
@if(DEPTH_PREPASS && !(WEBGL2 && MULTISAMPLED))
import bevy_pbr::prepass::utils::prepass_depth;
@if(TONEMAP_IN_SHADER)
import bevy_core_pipeline::tonemapping::tone_mapping;
@if(DISTANCE_FOG)
import bevy_pbr::render::{mesh_view_bindings::fog, pbr_functions::apply_fog};

struct GroundUniforms {
    size: vec4<f32>, // outer radius or length, inner radius or half width, sin and cos of the half angle
    tint: vec4<f32>,
    hot: vec4<f32>,
    kind: u32,
    pattern: u32,
    half_height: f32,
    center: f32,
    edge: f32,
    glow: f32,
    spill: f32,
    body: f32,
    shade: f32,
    tile: f32,
    clock: f32,
    has_front: u32,
    front: f32,
    front_width: f32,
    wake: f32,
    slope: f32,
    has_surface: u32,
    surface: f32,
    body_count: u32,
    bodies: array<vec4<f32>, 12>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(101) var base_color_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(102) var base_color_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(105) var<uniform> ground: GroundUniforms;

const DISC: u32 = 0u;
const RING: u32 = 1u;
const LANE: u32 = 2u;
const CONE: u32 = 3u;

// Baked once in ground.rs: smooth noise, three octaves of it, distance to the nearest
// plate border and the plate's value. The tile holds 32 noise cells or 8 plates.
@group(constants::MATERIAL_BIND_GROUP) @binding(107) var field: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(108) var field_sampler: sampler;

// Texels covered by one pixel of ground, per unit of tile frequency.
var<private> footprint: f32;

fn tile(uv: vec2<f32>, frequency: f32) -> vec4<f32> {
    return textureSampleLevel(field, field_sampler, uv, log2(max(footprint * frequency, 1.0)));
}

fn noise(p: vec2<f32>, scale: f32) -> f32 {
    return tile(p * scale / 32.0, scale / 32.0).r;
}

fn fbm(p: vec2<f32>, scale: f32) -> f32 {
    return tile(p * scale / 8.0, scale / 8.0).g;
}

fn plates(p: vec2<f32>, scale: f32) -> vec2<f32> {
    return tile(p * scale / 8.0, scale / 8.0).ba;
}

fn hash2(cell: vec2<f32>) -> vec2<f32> {
    var p = fract(cell.xyx * vec3(0.1031, 0.1030, 0.0973));
    p += dot(p, p.yzx + 33.33);
    return fract((p.xx + p.yz) * p.zy);
}

const TWIST: mat2x2<f32> = mat2x2(0.8, 0.6, -0.6, 0.8);

// Lit domes that swell, then burst: one per cell, in a new spot on every pass.
fn bubbles(point: vec2<f32>, time: f32) -> f32 {
    let cell = floor(point);
    let h = hash2(cell);
    let life = time * (0.3 + 0.5 * h.y) + h.x * 9.0;
    let spot = hash2(cell + floor(life) * 7.0);
    let age = fract(life);
    let r = (0.06 + 0.19 * spot.x * spot.y) * sqrt(age);
    let delta = (point - cell - 0.27 - 0.46 * spot) / r;
    let d = length(delta);
    let skin = smoothstep(1.12, 0.96, d) * (0.12 + 0.85 * pow(min(d, 1.0), 4.0) * (0.55 - 0.45 * delta.y));
    let glint = exp(-dot(delta + 0.38, delta + 0.38) * 14.0);
    let burst = smoothstep(0.93, 1.0, age);
    return (skin + 1.5 * glint) * (1.0 - burst) + burst * (1.0 - age) * 12.0 * exp(-pow((d - 1.2) / 0.12, 2.0));
}

// x across (always positive), y forward.
fn boundary(p: vec2<f32>) -> f32 {
    let a = ground.size.x;
    let b = ground.size.y;
    let r = length(p);
    if ground.kind == DISC { return r - a; }
    if ground.kind == RING { return max(r - a, b - r); }
    if ground.kind == LANE {
        let q = abs(vec2(p.x, p.y - 0.5 * a)) - vec2(b, 0.5 * a);
        return length(max(q, vec2(0.0))) + min(max(q.x, q.y), 0.0);
    }
    if ground.kind == CONE {
        let c = ground.size.zw;
        if c.y <= -0.99999 { return r - a; }
        let side = distance(p, c * clamp(dot(p, c), 0.0, a));
        return max(r - a, side * select(-1.0, 1.0, c.y * p.x - c.x * p.y > 0.0));
    }
    let q = vec2(b, a);
    let flank = distance(p, q * clamp(dot(p, q) / dot(q, q), 0.0, 1.0));
    let base = distance(p, vec2(clamp(p.x, 0.0, b), a));
    let outside = max(p.x * q.y - p.y * q.x, p.y - a);
    return min(flank, base) * select(-1.0, 1.0, outside > 0.0);
}

@if(DEPTH_PREPASS && !(WEBGL2 && MULTISAMPLED))
fn scene_at(coord: vec4<f32>) -> vec3<f32> {
    let depth = prepass_depth(coord, 0u);
    return position_ndc_to_world(vec3(frag_coord_to_ndc(coord).xy, max(depth, 0.000001)));
}

// Take the closer neighbor on each axis, so a silhouette in front of the
// ground doesn't bend the normal behind it.
@if(DEPTH_PREPASS && !(WEBGL2 && MULTISAMPLED))
fn scene_normal(coord: vec4<f32>, here: vec3<f32>) -> vec3<f32> {
    let x0 = here - scene_at(coord - vec4(1.0, 0.0, 0.0, 0.0));
    let x1 = scene_at(coord + vec4(1.0, 0.0, 0.0, 0.0)) - here;
    let y0 = here - scene_at(coord - vec4(0.0, 1.0, 0.0, 0.0));
    let y1 = scene_at(coord + vec4(0.0, 1.0, 0.0, 0.0)) - here;
    let x = select(x1, x0, dot(x0, x0) < dot(x1, x1));
    let y = select(y1, y0, dot(y0, y0) < dot(y1, y1));
    return normalize(cross(y, x));
}

// Anything above a body's feet and within its reach is that body. The limit climbs
// outward so a slope or a step beside it keeps its paint.
fn on_body(world: vec3<f32>) -> bool {
    for (var i = 0u; i < ground.body_count; i++) {
        let body = ground.bodies[i];
        let away = distance(world.xz, body.xz);
        if away < body.w && world.y > body.y + 0.22 + 0.45 * away { return true; }
    }
    return false;
}

fn heat(energy: f32) -> vec3<f32> {
    // Dim light is deep and saturated; only the peaks run hot.
    let tint = ground.tint.rgb;
    let peak = max(max(tint.r, tint.g), max(tint.b, 0.001));
    let deep = tint * (tint / peak);
    let color = mix(deep, tint, smoothstep(0.15, 0.9, energy)) * energy;
    return color + ground.hot.rgb * pow(max(energy - 0.75, 0.0), 1.5);
}

@fragment
fn fragment(input: VertexOutput) -> FragmentOutput {
    var out: FragmentOutput;
    out.color = vec4(0.0);
@if(DEPTH_PREPASS && !(WEBGL2 && MULTISAMPLED)) {
    if prepass_depth(input.position, 0u) <= 0.0 { discard; }
    var world = scene_at(input.position);
    // Translucent surfaces aren't in the prepass. Stop at the given one if it comes first.
    var floating = false;
    let origin = view.world_position.xyz;
    if ground.has_surface != 0u {
        let t = (ground.surface - origin.y) / (world.y - origin.y);
        if t > 0.0 && t < 1.0 {
            world = mix(origin, world, t);
            floating = true;
        }
    }
    let model = get_world_from_local(input.instance_index);
    let delta = world - model[3].xyz;
    let height = dot(delta, normalize(model[1].xyz)) / ground.half_height;
    let across = dot(delta, normalize(model[0].xyz));
    let along = ground.center - dot(delta, normalize(model[2].xyz));
    let d = boundary(vec2(abs(across), along));
    let reach = ground.spill * 5.0 + 0.1;
    if abs(height) > 1.0 || d > reach { discard; }

    var normal = vec3(0.0, 1.0, 0.0);
    if !floating { normal = scene_normal(input.position, world); }
    let facing = smoothstep(ground.slope, min(ground.slope + 0.2, 1.0), normal.y + 0.0001);
    let cover = facing * smoothstep(1.0, 0.85, abs(height));
    if cover <= 0.0 { discard; }
    if !floating && on_body(world) { discard; }

    let p = vec2(across, along);
    let r = length(p);
    let time = ground.clock;
    let eye = view.world_position.xyz - world;
    let range = length(eye);
    // One pixel on the ground. Lines never get thinner than this, so they
    // stay solid at a distance instead of breaking into dashes.
    let pixel = 2.0 * range / (view.clip_from_view[1][1] * view.viewport.w);
    let grazing = pixel / max(abs(dot(eye / range, normal)), 0.12);
    let inside = smoothstep(0.5 * grazing, -0.5 * grazing, d);
    let depth_in = max(-d, 0.0);

    footprint = 512.0 * sqrt(pixel * grazing);

    // Warped noise shared by the edge, the front and the pattern.
    let fine = 1.0 / ground.tile;
    let warp = vec2(noise(p + vec2(0.0, time * 0.35 * ground.tile), 1.3 * fine), noise(p + vec2(7.1 - time * 0.3 * ground.tile, 3.7), 1.3 * fine));
    let bent = p + ground.tile * 1.5 * (warp - 0.5);
    let flow = fbm(bent + ground.tile * time * vec2(0.1, -0.15), 1.15 * fine);
    let vein = pow(1.0 - abs(2.0 * flow - 1.0), 5.0);

    // Finer noise along the boundary, so the line burns instead of being drawn.
    let fray = noise(bent + time * vec2(0.33, -0.22), 2.7);
    let flare = fbm(p + 1.2 * warp - vec2(time * 0.3, 0.0), 1.1);
    var core = 0.0;
    if ground.edge > 0.0 {
        let line = max(ground.edge * (0.35 + 1.0 * fray * fray + 0.5 * vein), 1.3 * pixel);
        core = smoothstep(line + 0.6 * ground.edge + 0.5 * grazing, 0.35 * line, depth_in) * inside;
        core *= (0.6 + 1.1 * flare) * saturate(ground.edge / (0.4 * grazing) + 0.4);
        // The back of a moving band is a quieter line than its front.
        if ground.kind == RING { core *= mix(0.35, 1.0, smoothstep(0.0, 0.3, (r - ground.size.y) / (ground.size.x - ground.size.y))); }
    }
    var rim = 0.0;
    if ground.glow > 0.0 {
        // Tongues of light reach inward where the noise is strong.
        let tongue = ground.glow * (0.12 + 2.6 * flare * flare * flare + 0.55 * vein * flare + 0.35 * fray * flow);
        rim = exp(-depth_in / tongue) * inside * (0.35 + 0.9 * flare);
    }
    var halo = 0.0;
    if ground.spill > 0.0 {
        halo = exp(-max(d, 0.0) / ground.spill) * (1.0 - inside) * (0.5 + flare);
    }

    // 0 at the origin, 1 at the far boundary.
    var extent = ground.size.x;
    var travel = r;
    if ground.kind == RING {
        extent = ground.size.x - ground.size.y;
        travel = r - ground.size.y;
    } else if ground.kind == LANE || ground.kind > CONE {
        travel = along;
    }

    // Pattern energy: under 0.75 it glows in the tint, above that it runs hot.
    var detail = 0.0;
    var crust = 0.0; // extra darkness, for detail that sits on top of the ground
    switch ground.pattern {
        case 1u: {
            detail = 0.12 * flow + 0.95 * vein * (0.4 + 0.9 * flare);
        }
        case 2u: {
            // Wide, hot seams that thin out and die between dark plates.
            let shift = p + ground.tile * (0.75 * (warp - 0.5) + 0.12 * (fray - 0.5));
            let plate = plates(shift, fine);
            let live = smoothstep(0.32, 0.72, flare + 0.16 * sin(time * 1.3 + 8.0 * flow));
            let width = mix(0.012, 0.085, live * live) + 0.3 * grazing * fine;
            let crack = smoothstep(width * 1.5, width * 0.35, plate.x);
            let under = exp(-plate.x / (0.05 + 0.16 * live));
            let small = plates(TWIST * shift + 11.0, 2.6 * fine).x;
            let hair = smoothstep(0.075, 0.0, small) * 0.32 * live;
            detail = crack * (0.35 + 1.05 * live) + under * 0.6 * live + hair;
            crust = (1.0 - crack) * (0.55 + 0.5 * noise(p, 9.0)) * (0.7 + 0.3 * plate.y);
        }
        case 3u: {
            // Thick liquid with froth gathering along the edge.
            let froth = 0.35 + 0.9 * exp(-depth_in / 0.55);
            let swirl = pow(1.0 - abs(2.0 * fbm(p + ground.tile * (2.4 * warp + time * 0.09), 0.8 * fine) - 1.0), 3.0);
            detail = 0.07 + 0.5 * swirl * swirl * flare + 0.3 * vein * flare
                + froth * (bubbles(p * 1.7, time) + 0.8 * bubbles(TWIST * p * 3.1, time * 1.1) + 0.6 * bubbles(p * 5.6 + 5.0, time * 1.3));
            crust = 0.95 - 0.5 * swirl;
        }
        case 4u: {
            let crest = fract((travel + 0.5 * ground.tile * (flow - 0.5)) / ground.tile - time);
            // Steep in front, long behind, and torn along its length.
            let swell = pow(crest, 5.0) * smoothstep(1.0, 0.93, crest);
            let torn = 0.2 + 1.2 * smoothstep(0.3, 0.7, noise(bent, 1.7 * fine));
            detail = swell * torn * 1.5 + 0.2 * vein * flare;
            crust = 0.3 * swell;
        }
        case 5u: {
            let half_width = select(ground.size.y, 0.5 * ground.tile, ground.kind <= RING);
            let bend = abs(across) / half_width;
            let step = fract((along + 0.75 * half_width * bend) / ground.tile - time);
            let blur = 0.5 * grazing / ground.tile;
            // A blade of fire: solid at the tip, drawn out and torn toward the wings.
            let tear = 0.75 * bend * fray + 0.45 * (1.0 - flare) * bend;
            let blade = 0.26 * pow(saturate(1.0 - bend / 0.88), 0.7) * (0.5 + 1.1 * fray);
            let arrow = smoothstep(1.0 - blade - 0.12 - blur, 1.0 - 0.4 * blade, step) * smoothstep(1.0, 0.985 - blur, step)
                * smoothstep(0.0, 0.05, blade) * saturate(1.25 - 1.5 * tear);
            let ember = pow(step, 2.5) * pow(saturate(1.0 - bend), 0.8) * (0.3 + flare);
            // Arrows the front has passed burn; the rest smolder.
            let lit = select(0.55, 0.3 + 0.95 * smoothstep(0.02, -0.03, travel / extent - ground.front), ground.has_front != 0u);
            detail = (arrow * (0.55 + 0.9 * flare) + 0.5 * ember) * lit + 0.35 * vein * flare;
            crust = 0.45 * (1.0 - arrow);
        }
        case 6u: {
            let texel = textureSampleLevel(base_color_texture, base_color_sampler, fract(p / ground.tile), 0.0);
            detail = texel.a * (0.45 + 0.8 * flow);
        }
        case 7u: {
            // Ice: broad facets, and needles that grow in from their borders.
            let facet = plates(p + 0.35 * ground.tile * (warp - 0.5), fine);
            let grain = select(TWIST * p, p.yx, facet.y > 0.5) * vec2(1.0, 0.24);
            let needle = plates(grain + 5.0 * facet.y, 4.2 * fine).x;
            let feather = exp(-facet.x * 6.5);
            let crack = smoothstep(0.035 + 0.3 * grazing * fine, 0.0, facet.x);
            // Each facet catches the light from its own angle.
            let sheen = pow(saturate(0.5 + 0.5 * sin(facet.y * 40.0 + 1.6 * dot(eye / range, vec3(1.0, 0.0, 1.0)) + 0.5 * time)), 6.0);
            detail = crack * (0.35 + 0.8 * flare) + feather * (0.15 + 0.75 * smoothstep(0.16, 0.0, needle)) + sheen * (0.1 + 0.3 * flow);
            crust = 0.35 + 0.45 * facet.y;
        }
        case 8u: {
            // Broken ground: plates split along spokes from the origin, dark in the
            // gaps, with dust-light catching the lifted edges.
            let turn = atan2(across, along) / 6.2831853;
            // One crater in the middle instead of ever smaller plates.
            let reach = log(max(r, 0.45)) * 0.24;
            let shaken = 0.05 * (warp - 0.5) + 0.02 * (fray - 0.5);
            let polar = vec2(turn, reach) + shaken;
            let around = 8.0 / (6.2831853 * max(r, 0.45));
            let slab = tile(polar, around / 8.0).ba;
            let chip = tile(polar * vec2(3.0, 2.6) + 0.37, 3.0 * around / 8.0).ba;
            let size = 1.0 / around; // metres per plate
            let gap = 0.018 + 0.05 * flare;
            let split = smoothstep(gap + 0.4 * grazing, 0.3 * gap, slab.x * size);
            let shard = smoothstep(0.5 * gap + 0.3 * grazing, 0.0, chip.x * size / 3.0) * smoothstep(0.35, 0.6, flare);
            // Only the side facing away from the blow catches light.
            let lifted = smoothstep(gap + 0.035, gap, slab.x * size) * (1.0 - split) * smoothstep(0.35, 0.8, noise(p, 1.9));
            let dust = flow * flow * exp(-depth_in / 0.5);
            let crater = smoothstep(0.75, 0.2, r + 0.5 * (fray - 0.5));
            detail = 0.8 * lifted * (0.3 + flare) + 0.5 * dust + 0.05 * slab.y + 0.12 * vein * flare;
            crust = max(max(split, 0.8 * shard), 0.8 * crater) * 1.6 + 0.7 * slab.y + 0.25 * (1.0 - flow);
        }
        case 9u: {
            // Brushed streaks along the motion: around the origin for sweeps, down the
            // length for lanes.
            var grain = vec2(atan2(across, along) * max(r, 0.2), r);
            if ground.kind == LANE || ground.kind > CONE { grain = vec2(along, across); }
            grain += vec2(-time * 2.2 * ground.tile, 0.16 * (warp.x - 0.5));
            let broad = noise(grain * vec2(0.16, 1.0), 4.5 * fine);
            let hairs = noise(grain * vec2(0.09, 1.0) + 3.7, 13.0 * fine);
            let cut = smoothstep(0.55, 0.95, broad * 0.62 + hairs * 0.5);
            detail = cut * (0.45 + 0.9 * flare) + 0.4 * pow(hairs, 4.0) + 0.1 * flow;
            crust = 0.35 + 0.4 * broad;
        }
        case 10u: {
            // Knotted rope, a shade above the ground it lies on.
            let g = vec2(p.x + p.y, p.x - p.y) * 0.7071 * fine + 0.09 * (warp - 0.5);
            let off = g - round(g);
            let w = 0.06 + 0.25 * grazing * fine;
            let rope = smoothstep(vec2(w), vec2(0.35 * w), abs(off));
            let twist = 0.62 + 0.38 * sin(g.yx * 40.0 + off * 42.0);
            let knot = smoothstep(0.15, 0.09, length(off));
            let cord = max(max(rope.x * twist.x, rope.y * twist.y), 0.95 * knot);
            let under = abs(off + vec2(0.05, 0.04));
            detail = cord * (0.6 + 0.6 * flare) + 0.05 * flow;
            crust = 0.2 + 0.9 * smoothstep(2.2 * w, w, min(under.x, under.y)) * (1.0 - cord);
        }
        default: {}
    }
    // Keep the middle calm: the boundary is the message.
    detail *= ground.body * inside * mix(0.55, 1.0, exp(-depth_in / (0.35 * extent + 0.001)));

    var lip = 0.0;
    var trail = 0.0;
    if ground.has_front != 0u {
        let gap = travel - ground.front * extent;
        let thick = max(ground.front_width, grazing);
        let ragged = gap + 1.4 * ground.front_width * (fray - 0.5);
        lip = exp(-pow(ragged / thick, 2.0)) * inside * (0.55 + 0.95 * flare);
        if ground.wake != 0.0 {
            let behind = -ragged * sign(ground.wake);
            let long = abs(ground.wake) * (0.2 + 1.9 * flare * flare);
            trail = select(0.0, exp(-behind / long), behind > 0.0) * inside * (0.25 + 0.75 * vein + 0.35 * flow);
        }
    }

    let light = heat(detail + 0.6 * rim + 0.28 * halo + 0.6 * trail + 1.05 * core + 1.1 * lip);
    // Premultiplied: darken the ground first, then add light over it.
    let ink = ground.shade * (inside * (0.45 + 0.5 * crust + 0.4 * exp(-depth_in / 0.5)) + 0.5 * halo);
    let solid = saturate(ink + 0.45 * core + 0.35 * lip);
    var color_out = vec4(light, solid) * (cover * ground.tint.a);

    @if(DISTANCE_FOG) {
        // The scene underneath is already fogged. Fade this out by the same amount
        // rather than fogging a premultiplied color, which would light up the box.
        let white = apply_fog(fog, vec4(1.0), world, view.world_position.xyz, input.position.xy);
        let black = apply_fog(fog, vec4(vec3(0.0), 1.0), world, view.world_position.xyz, input.position.xy);
        color_out *= saturate(white.g - black.g);
    }
    @if(TONEMAP_IN_SHADER)
    color_out = tone_mapping(color_out, view.color_grading);
    out.color = color_out;
}
    return out;
}
