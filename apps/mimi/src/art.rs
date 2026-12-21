//! Картинки Mimi для пустых состояний и подсказок в приложениях.

use crate::gfx::Img;
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Pose { Hello, Happy, Oops, Work, Head, Sit }

pub fn get(p: Pose) -> Rc<Img> {
    thread_local! { static C: std::cell::RefCell<std::collections::HashMap<Pose, Rc<Img>>> = Default::default(); }
    C.with(|c| c.borrow_mut().entry(p).or_insert_with(|| Rc::new(Img::png(match p {
        Pose::Hello => include_bytes!("../assets/img/mimi_hello.png").as_slice(),
        Pose::Happy => include_bytes!("../assets/img/mimi_happy.png").as_slice(),
        Pose::Oops => include_bytes!("../assets/img/mimi_oops.png").as_slice(),
        Pose::Work => include_bytes!("../assets/img/mimi_work.png").as_slice(),
        Pose::Head => include_bytes!("../assets/img/mimi_head.png").as_slice(),
        Pose::Sit => include_bytes!("../assets/img/mimi_sit.png").as_slice(),
    }))).clone())
}

/// Mimi высотой h (dp) с левым нижним углом в (x, y_bottom)
pub fn draw(c: &mut crate::gfx::Canvas, p: Pose, x: f32, y_bottom: f32, h: f32) -> f32 {
    let img = get(p);
    let w = h * img.w() as f32 / img.h() as f32;
    c.image(&img, x, y_bottom - h, w, h, 1.0);
    w
}
