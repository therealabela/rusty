//! dump CAPTURE: what one frame is made of.
fn main() {
    rusty::capture::describe(&std::env::args().nth(1).unwrap());
}
