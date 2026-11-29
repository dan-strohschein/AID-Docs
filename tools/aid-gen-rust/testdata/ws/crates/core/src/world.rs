use std::collections::HashMap;
use crate::error::{CoreError, Result};
use crate::geom::shape::Shape;
use crate::Step;

pub struct Body {
    pub shape: Shape,
    pub(crate) mass: f32,
}

impl Body {
    pub fn energy(&self) -> f32 { self.shape.center().length() * self.mass }
}

/// The simulation world.
pub struct World {
    bodies: HashMap<u32, Body>,
    list: Vec<Body>,
}

impl World {
    pub fn new() -> Self { World { bodies: HashMap::new(), list: Vec::new() } }

    pub fn body(&self, id: u32) -> Result<&Body> {
        self.bodies.get(&id).ok_or(CoreError::NotFound(id))
    }

    pub fn total_energy(&self) -> f32 {
        let a: f32 = self.list.iter().map(|b| b.energy()).sum();
        let mut e = a;
        for b in &self.list {
            e += b.shape.center().length();
        }
        if let Some(b) = self.bodies.get(&0) {
            e += b.energy();
        }
        e + self.body(1).unwrap().energy() + helper()
    }

    #[deprecated(note = "use total_energy")]
    pub async fn old_energy(&mut self) -> f32 { std::env::var("WORLD_DEBUG").ok(); 0.0 }
}

impl Step for World {
    fn step(&mut self, _dt: f32) {
        let _ = self.total_energy();
    }
}

fn helper() -> f32 { 1.0 }

pub fn drive<S: Step>(s: &mut S) {
    s.run(3);
}

pub fn drive_dyn(s: &mut dyn Step) {
    s.step(1.0);
}
