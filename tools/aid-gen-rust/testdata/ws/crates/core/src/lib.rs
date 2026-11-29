//! Core math and world types. Second sentence.

pub mod error;
pub mod geom;
mod world;

pub use geom::vec::Vec3;
pub use world::World;

/// Max bodies in a world.
pub const MAX_BODIES: usize = 1024;

pub static COUNTER: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Things that can be stepped.
pub trait Step: Send {
    /// Advance by dt.
    fn step(&mut self, dt: f32);
    /// Run n steps.
    fn run(&mut self, n: u32) {
        for _ in 0..n {
            self.step(0.016);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn t() {}
}
