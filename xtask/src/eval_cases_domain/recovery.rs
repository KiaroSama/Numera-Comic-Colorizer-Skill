use crate::{Result, eval_cases::check};
use colorizer_io::{ImportOptions, InputSpec, import_project};
use colorizer_ir::*;
use std::fs;

pub(super) fn imports() -> Result<()> {
    for published in [false, true] {
        let temp = tempfile::tempdir()?;
        let root = WorkRoot::create(temp.path().join("book"))?;
        let input = temp.path().join("page.png");
        image::RgbImage::from_pixel(3, 3, image::Rgb([210, 150, 80])).save(&input)?;
        let original = Sha256Digest::from_file(&input)?;
        let sentinel = root.path().join("independent.txt");
        fs::write(&sentinel, b"independent bytes")?;
        let stage = root.path().join(".import.stage");
        let state = root.path().join(".import.state.json");
        let manifest = root.path().join("project.json");
        let spec = InputSpec::SingleImage(input.clone());
        let accepted = if published {
            let project = import_project(&spec, &ImportOptions::default(), &root)?;
            for relative in [
                &project.pages[0].original_relpath,
                &project.pages[0].canonical_relpath,
            ] {
                let link = stage.join(relative.as_str());
                fs::create_dir_all(link.parent().ok_or("missing staged parent")?)?;
                fs::hard_link(root.resolve(relative)?, link)?;
            }
            Some(Sha256Digest::from_file(&manifest)?)
        } else {
            fs::create_dir_all(stage.join("source"))?;
            fs::write(stage.join("source/p00001.png"), b"unfinished")?;
            fs::hard_link(
                stage.join("source/p00001.png"),
                root.path().join("source/p00001.png"),
            )?;
            None
        };
        fs::write(&state, br#"{"version":1,"stage":".import.stage"}"#)?;
        let first = import_project(&spec, &ImportOptions::default(), &root);
        if published {
            check(
                first.is_err(),
                "published import refuses duplicate promotion",
            )?;
        } else {
            first?;
        }
        let current = Sha256Digest::from_file(&manifest)?;
        for _ in 0..2 {
            let project = load_project(&root)?;
            check(
                import_project(&spec, &ImportOptions::default(), &root).is_err()
                    && Sha256Digest::from_file(&manifest)? == current
                    && accepted.as_ref().is_none_or(|hash| hash == &current)
                    && Sha256Digest::from_file(root.resolve(&project.pages[0].original_relpath)?)?
                        == original
                    && Sha256Digest::from_file(&input)? == original
                    && fs::read(&sentinel)? == b"independent bytes"
                    && !stage.exists()
                    && !state.exists(),
                "import recovery preserves original and published state during repeated retries",
            )?;
        }
    }
    Ok(())
}
