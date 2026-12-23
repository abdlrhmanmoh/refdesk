struct Vertex {
    @builtin(position) position: vec4f,
    @location(0) uv: vec2f,
    @location(1) opacity: f32,
}

@vertex fn vertex(@location(0) xyuv: vec4f, @location(1) opacity: f32) -> Vertex {
    return Vertex(vec4f(xyuv.xy, 0.0, 1.0), xyuv.zw, opacity);
}

@group(0) @binding(0) var image: texture_2d<f32>;
@group(0) @binding(1) var filter_image: sampler;

@fragment fn fragment(in: Vertex) -> @location(0) vec4f {
    let color = textureSample(image, filter_image, in.uv);
    return vec4f(color.rgb, color.a * in.opacity);
}
