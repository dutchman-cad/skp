//! Says why bodies are open in a folder of `.skp` files, as `examples/why_open.rs` does. Run it
//! with `DUTCHMAN_SKP_FILES=<folder> cargo test --test why_open -- --ignored --nocapture`.
//! With `DUTCHMAN_SKP_SEW=1`, pieces stored in separate groups are joined first.

use dutchman_skp::Options;

#[path = "../examples/why_open.rs"]
#[allow(dead_code)] // Its `main` is for the example.
mod why_open;

#[test]
#[ignore = "reads files that are not in this repository"]
fn why_open_bodies() {
    let folder = std::env::var_os("DUTCHMAN_SKP_FILES")
        .expect("set DUTCHMAN_SKP_FILES to a folder of .skp files");
    let sew = std::env::var_os("DUTCHMAN_SKP_SEW").is_some();
    let options = Options {
        sew,
        ..Options::default()
    };
    why_open::report(&[folder.into()], &options);
}
