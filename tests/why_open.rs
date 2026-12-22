//! Says why bodies are open in a folder of `.skp` files, as `examples/why_open.rs` does. Run it
//! with `DUTCHMAN_SKP_FILES=<folder> cargo test --test why_open -- --ignored --nocapture`.

#[path = "../examples/why_open.rs"]
#[allow(dead_code)] // Its `main` is for the example.
mod why_open;

#[test]
#[ignore = "reads files that are not in this repository"]
fn why_open_bodies() {
    let folder = std::env::var_os("DUTCHMAN_SKP_FILES")
        .expect("set DUTCHMAN_SKP_FILES to a folder of .skp files");
    why_open::report(&[folder.into()]);
}
