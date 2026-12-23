mod koji;

use koji::{koji, scratch};

const LANGUAGE: &str = include_str!("../docs/language.md");
const JSX: &str = include_str!("../docs/jsx.md");

#[test]
fn the_readme_samples_compile() {
    let dir = scratch("readme");
    let mut blocks = 0;
    for block in include_str!("../README.md").split("```ts").skip(1) {
        let source = block.split_once('\n').unwrap().1.split("```").next().unwrap();
        let file = dir.join("readme.koji");
        std::fs::write(&file, source).unwrap();
        let run = koji(&["check", file.to_str().unwrap()]);
        assert!(run.ok, "{}", run.err);
        blocks += 1;
    }
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(blocks, 2);
}

#[test]
fn every_block_in_the_docs_passes() {
    let dir = scratch("docs");
    let mut wrong = Vec::new();
    let mut blocks = 0;
    let docs = [LANGUAGE, JSX].into_iter();
    for block in docs.flat_map(|doc| doc.split("```koji\n").skip(1)) {
        let source = block.split("```").next().unwrap();
        blocks += 1;
        let file = dir.join(format!("block-{blocks}.koji"));
        std::fs::write(&file, source).unwrap();
        let run = koji(&["test", file.to_str().unwrap()]);
        if !run.ok {
            wrong.push(format!("block {blocks}\n{}{}", run.out, run.err));
        }
    }
    std::fs::remove_dir_all(dir).unwrap();
    assert!(blocks > 0);
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
}
