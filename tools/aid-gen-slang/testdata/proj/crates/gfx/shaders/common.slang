// Shared types for the gfx kernels.
module common;
__exported import util;

/// Rows per tile.
public static const uint TILE = 16;

// Something that can be sampled.
public interface ISampler {
    float4 sample(float2 uv);
    float4 sample_lod(float2 uv, float lod) { return sample(uv); }
}

// A constant-colour sampler.
public struct Flat : ISampler {
    public float4 color;
    public float4 sample(float2 uv) { return color * scale(uv.x); }
    __init(float4 c) { color = c; }
};

public struct Ray {
    public float3 origin;
    public float3 dir;
};

extension Ray {
    // The point `t` along the ray.
    public float3 at(float t) { return origin + dir * t; }
}

public float4 shade<S : ISampler>(S s, float2 uv) { return s.sample_lod(uv, 0.0); }
