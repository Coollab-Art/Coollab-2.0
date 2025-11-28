use convgraph::*;

#[test]
fn test_color_spaces() {
    let mut manager = Manager::new();
    manager.add_conversion(
        "XYZ".to_owned(),
        "LinearRGB".to_owned(),
        "xyz_to_linear".to_owned(),
    );
    manager.add_conversion(
        "LinearRGB".to_owned(),
        "XYZ".to_owned(),
        "linear_to_xyz".to_owned(),
    );
    manager.add_conversion(
        "sRGB".to_owned(),
        "LinearRGB".to_owned(),
        "srgb_to_linear".to_owned(),
    );
    manager.add_conversion(
        "LinearRGB".to_owned(),
        "sRGB".to_owned(),
        "linear_to_srgb".to_owned(),
    );
    manager.add_conversion("HSL".to_owned(), "XYZ".to_owned(), "hsl_to_xyz".to_owned());
    manager.add_conversion(
        "Float".to_owned(),
        "XYZ".to_owned(),
        "hsl_to_xyz".to_owned(),
    );
    manager.add_conversion(
        "HSV".to_owned(),
        "LinearRGB".to_owned(),
        "hsv_to_linear".to_owned(),
    );
    assert_eq!(
        manager.find_conversion("HSV".to_owned(), "sRGB".to_owned()),
        Some(vec![
            "hsv_to_linear".to_owned(),
            "linear_to_srgb".to_owned()
        ])
    );
    assert_eq!(
        manager.find_conversion("HSL".to_owned(), "sRGB".to_owned()),
        Some(vec![
            "hsl_to_xyz".to_owned(),
            "xyz_to_linear".to_owned(),
            "linear_to_srgb".to_owned()
        ])
    );
    assert_eq!(
        manager.find_conversion("XYZ".to_owned(), "sRGB".to_owned()),
        Some(vec![
            "xyz_to_linear".to_owned(),
            "linear_to_srgb".to_owned()
        ])
    );
}
