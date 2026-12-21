use super::*;

#[test]
fn reg_mask_detection_reuses_automatic_shapes() {
    let temp = tempfile::tempdir().unwrap();
    colorizer_host::generate_exchange_examples(temp.path()).unwrap();
    let root = WorkRoot::open(temp.path()).unwrap();
    let mut project = load_project(&root).unwrap();
    let page = &mut project.pages[0];
    page.mask_rev = None;
    let img = source(&root, page).unwrap();
    let policy = ProtectionPolicy::default();
    let expected = colorizer_vision::detect_protection(&img, policy.halo).unwrap();
    let prior_u = vec![255; (page.width * page.height) as usize];
    let (_, buffers, _, shapes) = colorizer_vision::masks::build_masks_with_shapes(
        page,
        &img,
        &policy,
        &root,
        Some(&prior_u),
    )
    .unwrap();
    assert_eq!(buffers.u, prior_u);
    assert_eq!(
        shapes
            .iter()
            .map(|s| (&s.kind, s.bounds))
            .collect::<Vec<_>>(),
        expected
            .shapes
            .iter()
            .map(|s| (&s.kind, s.bounds))
            .collect::<Vec<_>>()
    );
}
