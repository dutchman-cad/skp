# Contributing

Thanks for helping. Say hi on the issue you're picking up before you start, so nobody duplicates the
work. Small PRs are easiest to review.

## Rules

- **No SketchUp SDK** and no SketchUp program code, in the crate, the tests or anything you use to
  write them.
- **Never open or copy from the `blender-openskp` add-on.** It is GPL, and nothing GPL may enter
  this crate. Build on OpenSKP's MIT Rust crate, which is a dependency here.
- **Public test files only.** A fixture must be a file you made yourself and release as CC0, or a
  public file under CC0 or another permissive license, recorded in
  [tests/fixtures/README.md](tests/fixtures/README.md). Never add a file someone sent you privately,
  a client's or employer's model, or one whose license you can't state.
- **Never panic on input.** A bad file returns an `Error`.
- Dutchman's own [CONTRIBUTING.md](https://github.com/dutchman-cad/dutchman/blob/main/CONTRIBUTING.md)
  applies too.

## Before you push

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

CI runs the same on Linux, Windows and macOS.
