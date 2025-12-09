use nokhwa::query;

// Use human_name as the id, and if it's not found fallback to whatever camera is available

pub fn test() {
    // nokhwa::nokhwa_initialize(on_complete);
    // Query all available camera devices
    loop {
        println!("{:?}", nokhwa::query(nokhwa::native_api_backend().unwrap()));
    }
    // let cameras = query(nokhwa::utils::Query::default()).expect("Failed to query cameras");

    // for (index, camera_info) in cameras.iter().enumerate() {
    //     println!("Camera {}:", index);
    //     println!("  Index: {}", camera_info.index());
    //     println!("  Name:  {}", camera_info.human_name());
    //     println!();
    // }
}
