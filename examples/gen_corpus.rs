//! Writes the synthetic corpus: `cargo run --example gen_corpus -- <folder>`.
#[path = "../tests/corpus/mod.rs"]
mod corpus;
#[path = "../tests/encrypted/mod.rs"]
mod encrypted;

fn main() -> std::io::Result<()> {
    let folder = std::env::args().nth(1).unwrap_or_else(|| "corpus".into());
    std::fs::create_dir_all(&folder)?;
    for case in corpus::all() {
        let path = std::path::Path::new(&folder).join(format!("{}.pdf", case.name));
        std::fs::write(&path, &case.bytes)?;
        let kinds: Vec<_> = case.expect.iter().map(|e| e.kind).collect();
        println!("{} expect {:?}", path.display(), kinds);
    }
    let locked = std::path::Path::new(&folder).join("encrypted");
    std::fs::create_dir_all(&locked)?;
    for (name, bytes) in encrypted::all(&corpus::defects()[0].bytes) {
        std::fs::write(locked.join(format!("{name}.pdf")), bytes)?;
    }
    println!("{}: 10 encrypted files", locked.display());
    Ok(())
}
