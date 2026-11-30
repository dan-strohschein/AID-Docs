use core2::{Vec3, World};
use core2::geom::shape::Shape;
use std::sync::{Arc, Mutex};

struct App {
    world: Arc<Mutex<World>>,
}

impl App {
    fn tick(&self) -> f32 {
        let w = self.world.lock().unwrap();
        w.total_energy()
    }
}

fn main() {
    let v = Vec3::new(1.0, 2.0, 3.0);
    println!("{}", v.normalized().length());
    let s = Shape::Point(v);
    let _ = s.center();
    let app = App { world: Arc::new(Mutex::new(World::new())) };
    app.tick();
    let mut w = World::new();
    core2::Step::run(&mut w, 2);
}

fn load_shader(_file: &str, _entry: &str) {}

/// Builds the post-processing pipelines.
fn pipelines() {
    load_shader("blur.slang", "blur_h");
    load_shader("post/blur.slang", "blur_v");
    load_shader("missing.slang", "nope");
    let _ = format!("{}", "tonemap.slang");
}
