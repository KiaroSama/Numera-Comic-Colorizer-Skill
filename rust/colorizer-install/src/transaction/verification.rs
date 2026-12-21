use super::*;

/// Exercise both sides of the update commit marker in an owned temporary directory.
pub fn verify_update_recovery() -> InstallResult<()> {
    for committed in [false, true] {
        let temporary = tempfile::tempdir()?;
        let root = temporary.path().canonicalize()?;
        let assets = [
            ("skill.md", b"old skill".as_slice(), b"new skill".as_slice()),
            (
                OWNERSHIP_MANIFEST,
                b"old manifest".as_slice(),
                b"new manifest".as_slice(),
            ),
        ];
        let sentinel = root.join("peer.txt");
        fs::write(&sentinel, b"independent file")?;
        for (path, before, _) in assets {
            fs::write(root.join(path), before)?;
        }
        {
            let journal = Journal {
                ownership: OWNERSHIP_MARKER.into(),
                linked_staging: true,
                swaps: assets
                    .iter()
                    .map(|(relpath, before, after)| Swap {
                        relpath: (*relpath).into(),
                        before: Some(digest(before)),
                        after: Some(digest(after)),
                    })
                    .collect(),
                create_dirs: vec![],
                retire_dirs: vec![],
            };
            let tx = Transaction::begin(&root, journal)?;
            for (i, (_, _, after)) in assets.iter().enumerate() {
                fs::write(tx.stage(i), after)?;
                tx.publish_one(i, &tx.journal.swaps[i])?;
            }
            if committed {
                persist_noclobber(&tx.dir().join(PENDING), &tx.dir().join(COMMITTED))?;
            }
        }
        for _ in 0..2 {
            recover(&root)?;
            for (path, before, after) in assets {
                let expected = if committed { after } else { before };
                if digest(&fs::read(root.join(path))?) != digest(expected) {
                    return Err(InstallError::Invalid(
                        "update recovery changed verified asset bytes",
                    ));
                }
            }
            if fs::read(&sentinel)? != b"independent file" || root.join(TRANSACTION_DIR).exists() {
                return Err(InstallError::Invalid(
                    "update recovery changed an unrelated file or left a journal",
                ));
            }
        }
    }
    Ok(())
}
