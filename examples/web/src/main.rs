fn main() {
    let fx = std::env::args().any(|arg| arg == "--fx");
    rndr_render::run(if fx {
        web_hello::fx::app()
    } else {
        web_hello::app()
    });
}
