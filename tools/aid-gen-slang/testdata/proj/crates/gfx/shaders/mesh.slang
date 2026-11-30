import common;

struct MeshVertex { float4 pos : SV_Position; };

[shader("mesh")]
[outputtopology("triangle")]
[numthreads(1, 1, 1)]
void ms_main(out indices uint3 triangles[1], out vertices MeshVertex vertices[3]) {
    SetMeshOutputCounts(3, 1);
    Ray r;
    vertices[0].pos = float4(r.at(0.5), 1.0);
}
