mod kome;

use kome::{kome, scratch};

const LANGUAGE: &str = include_str!("../docs/language.md");

#[test]
fn the_readme_sample_compiles() {
    let dir = scratch("readme");
    let source =
        include_str!("../README.md").split("```ts\n").nth(1).unwrap().split("```").next().unwrap();
    let file = dir.join("readme.kome");
    std::fs::write(&file, source).unwrap();
    let run = kome(&["check", file.to_str().unwrap()]);
    std::fs::remove_dir_all(dir).unwrap();
    assert!(run.ok, "{}", run.err);
}

#[test]
fn every_block_in_the_language_doc_passes() {
    let dir = scratch("docs");
    let mut wrong = Vec::new();
    let mut blocks = 0;
    for block in LANGUAGE.split("```kome\n").skip(1) {
        let source = block.split("```").next().unwrap();
        blocks += 1;
        let file = dir.join(format!("block-{blocks}.kome"));
        std::fs::write(&file, source).unwrap();
        let run = kome(&["test", file.to_str().unwrap()]);
        if !run.ok {
            wrong.push(format!("block {blocks}\n{}{}", run.out, run.err));
        }
    }
    std::fs::remove_dir_all(dir).unwrap();
    assert!(blocks > 0);
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
}
