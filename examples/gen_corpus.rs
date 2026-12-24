//! Writes the synthetic corpus: `cargo run --example gen_corpus -- <folder>`.
#[path = "../tests/corpus/mod.rs"]
mod corpus;

fn main() -> std::io::Result<()> {
    let folder = std::env::args().nth(1).unwrap_or_else(|| "corpus".into());
    std::fs::create_dir_all(&folder)?;
    for case in corpus::all() {
        let path = std::path::Path::new(&folder).join(format!("{}.pdf", case.name));
        std::fs::write(&path, &case.bytes)?;
        let kinds: Vec<_> = case.expect.iter().map(|e| e.kind).collect();
        println!("{} expect {:?}", path.display(), kinds);
    }
    Ok(())
}
