pub enum WindowFramerate {
    VSync, // Use the monitor's refresh rate // NB: this will not be a fixed framerate, maybe more like a trigger that sends us events when we need to redraw
    Custom(f64),
    AsFastAsPossible,
}

pub enum RenderOutput {
    Window {
        name: String,
        framerate: WindowFramerate,
        // color_space (Auto) // Should it even be configurable? Maybe we should split OutputConfig (what the user choses), adn then we compute an Output with all the fields (actual framerate, colro space, fixed time vs real time, etc.) The Output doesn't depend on the kind at all (window vs spout vs video export)
        // alpha_space
    },
    SpoutSyphon {
        name: String,
        framerate: f64,
        resolution: i32,
    },
    // Video Export
}
