cbuffer CompositeParams: register(b0) {
    uint linearize;
    uint3 pad;
};

Texture2D<float4> t_overlay: register(t0);
SamplerState s_overlay: register(s0);

struct VertexOutput {
    float4 position: SV_Position;
    float2 uv: TEXCOORD0;
};

// One triangle that covers the screen, no vertex buffer needed.
VertexOutput composite_vertex(uint vertex_id: SV_VertexID) {
    VertexOutput output;
    output.uv = float2((vertex_id << 1) & 2, vertex_id & 2);
    output.position = float4(output.uv * float2(2.0, -2.0) + float2(-1.0, 1.0), 0.0, 1.0);
    return output;
}

float3 srgb_to_linear(float3 color) {
    float3 low = color / 12.92;
    float3 high = pow(max((color + 0.055) / 1.055, 0.0), 2.4);
    return lerp(high, low, step(color, 0.04045));
}

float4 composite_fragment(VertexOutput input): SV_Target {
    float4 color = t_overlay.Sample(s_overlay, input.uv);
    // The overlay is premultiplied, so the curve has to run on straight color.
    if (linearize != 0 && color.a > 0.0) {
        color.rgb = srgb_to_linear(color.rgb / color.a) * color.a;
    }
    return color;
}
