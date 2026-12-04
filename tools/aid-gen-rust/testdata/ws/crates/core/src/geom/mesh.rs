//! Array element types inside generic containers.
use std::collections::HashMap;

use super::vec::Vec3;

/// A triangle mesh.
pub struct Mesh {
    pub vertices: Vec<Vec3>,
    pub triangles: Vec<[u32; 3]>,
    pub colors: Vec<[u8; 4]>,
    pub grid: Vec<Vec<[f32; 2]>>,
    pub tiles: [[u8; 4]; 2],
    pub bounds: Option<[f32; 6]>,
    pub indices: Box<[u32]>,
    pub groups: HashMap<String, [u32; 3]>,
    pub spans: Vec<(u32, [u16; 2])>,
}

/// Collision geometry.
pub enum Collider {
    TriMesh { vertices: Vec<Vec3>, triangles: Vec<[u32; 3]> },
    Quads(Vec<[u32; 4]>),
}

pub fn weld(triangles: Vec<[u32; 3]>, edges: &[[u32; 2]]) -> usize {
    triangles.len() + edges.len()
}
