cbuffer Warp : register(b0) {
    float4 source;
    float2 target;
    float progress;
    float edge;
};

Texture2D<float4> snapshot : register(t0);
SamplerState linearClamp : register(s0);

float4 vertex(uint id : SV_VertexID) : SV_Position {
    return float4(id == 1 ? 3.0 : -1.0, id == 2 ? -3.0 : 1.0, 0.0, 1.0);
}

float4 pixel(float4 position : SV_Position) : SV_Target {
    bool vertical = edge == 0.0;
    bool nearIsLow = edge == 1.0;
    float2 pixelPosition = vertical ? position.xy : position.yx;
    float2 destination = vertical ? target : target.yx;
    float2 low = vertical ? source.xy : source.yx;
    float2 high = vertical ? source.zw : source.wz;
    float nearAxial = nearIsLow ? low.y : high.y;
    float farAxial = nearIsLow ? high.y : low.y;

    // Keep the axial span positive even when the icon overlaps the window.
    float travel = smoothstep(0.0, 1.0, progress);
    float start = lerp(nearAxial, destination.y, travel);
    float end = start + (farAxial - nearAxial) * (1.0 - travel);
    float along = (pixelPosition.y - start) / (end - start);

    // The icon-facing side contracts first, with a smooth transition to the far edge.
    float pinch = smoothstep(0.0, 1.0, saturate(progress * (1.0 + 1.7 * (1.0 - saturate(along)))));
    float acrossLow = lerp(low.x, destination.x - 0.5, pinch);
    float acrossHigh = lerp(high.x, destination.x + 0.5, pinch);
    float across = (pixelPosition.x - acrossLow) / (acrossHigh - acrossLow);
    if (along < 0.0 || along > 1.0 || across < 0.0 || across > 1.0) discard;

    float axialUv = nearIsLow ? along : 1.0 - along;
    float2 uv = vertical ? float2(across, axialUv) : float2(axialUv, across);
    return snapshot.Sample(linearClamp, uv) * (1.0 - smoothstep(0.87, 1.0, progress));
}
