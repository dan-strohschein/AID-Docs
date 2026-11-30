// The tracing kernel.
import common;
#include "defs.slangh"

struct Push {
    uint count;
    float3* rays;
};

[[vk::binding(0, 1)]] RWStructuredBuffer<float4> g_out;
groupshared float s_tile[TILE];

#if 0
void dead() { gone(); }
#endif

#ifdef FANCY
float weight(float x, float y) {
#else
float weight(float x) {
#endif
    return sq(x);
}

[shader("compute")]
[numthreads(64, 1, 1)]
void trace_main(uint3 id : SV_DispatchThreadID, uniform Push push) {
    if (id.x >= push.count) return;
    Ray r;
    r.origin = push.rays[id.x];
    float3 p = r.at(weight(1.0));
    let f = Flat(float4(1.0));
    Flat g = f;
    g_out[id.x] = shade(f, p.xy) + g.sample(p.xy) * hash(id.x);
}

// Both branches are balanced, so the calls of each are kept.
float pick(float x) {
#ifdef FAST
    return sq(x);
#else
    return weight(x);
#endif
}
