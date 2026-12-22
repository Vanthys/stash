//! Prints LaTeX formulas translated to Typst, one per line.
fn main() {
    for latex in std::env::args().skip(1) {
        match stash_math::latex_to_typst(&latex) {
            Ok(typst) => println!("{typst}"),
            Err(e) => eprintln!("{latex}: {e}"),
        }
    }
}
