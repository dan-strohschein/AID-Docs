import common;

struct Push {
    uint src;
};

struct VsOut {
    float4 pos : SV_Position;
    float2 uv : TEXCOORD0;
};

[shader("vertex")]
VsOut vs(uint vid : SV_VertexID) {
    VsOut o;
    o.uv = float2((vid << 1) & 2, vid & 2);
    o.pos = float4(o.uv * 2.0 - 1.0, 0.0, 1.0);
    return o;
}

[shader("fragment")]
float4 fs(VsOut i, uniform Push push) : SV_Target {
    Flat f = Flat(float4(i.uv, 0.0, 1.0));
    return f.sample(i.uv);
}
