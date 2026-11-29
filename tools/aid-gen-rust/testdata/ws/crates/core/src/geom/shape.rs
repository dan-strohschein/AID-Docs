use super::vec::Vec3;

pub struct Config { pub sides: u32 }

pub enum Shape {
    Sphere { center: Vec3, radius: f32 },
    Point(Vec3),
}

impl Shape {
    pub fn center(&self) -> Vec3 {
        match self {
            Shape::Sphere { center, .. } => *center,
            Shape::Point(p) => p.normalized(),
        }
    }
}
