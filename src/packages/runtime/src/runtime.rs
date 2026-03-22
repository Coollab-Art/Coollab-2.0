use crate::gpu::mipmap_generator::MipmapGenerator;
use crate::gpu::texture_pool::TexturePool;
use crate::image_data::ImageData;
use crate::image_library::ImageLibrary;
use crate::output::*;
use crate::prelude::*;
use crate::resource_store::ResourceStore;
use crate::runtime_graph::*;
use crate::version_context::VersionContext;
use petgraph::graph::NodeIndex;
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use tracing::debug;
use utils::ImageSize;
use variables::prelude::*;

#[derive(Debug)]
pub struct Runtime {
    graph: RuntimeGraph,
    blackboard: Blackboard,
    internal_variables: Blackboard,
    wgpu: WgpuContext,
    window_output: Option<WindowOutput>,
    output_node_id: Option<RuntimeNodeId>, // TODO The main output node id of a graph should be stored in the graph itself, since we don't reuse a graph between outputs with different main node IDs.
    // TODO support multiple outputs (projector, preview, Spout, NDI, etc.)
    texture_pool: TexturePool,
    image_library: ImageLibrary,
    node_caches: HashMap<NodeIndex, NodeOutput>,
    resource_store: ResourceStore,
    mipmap_generator: MipmapGenerator,
    // osc_manager
    // midi_manager
    last_render_time: f32,
}

impl Runtime {
    pub fn new<W>(window: W, window_size: ImageSize) -> Self
    where
        W: HasWindowHandle + HasDisplayHandle + Send + Sync + 'static,
    {
        // TODO we shouldn't depend on the window like that
        let wgpu = {
            pollster::block_on(WgpuContext::new(window, window_size)) // TODO instead of pollster, reuse the tokio runtime?
        };
        let window_output = Some(WindowOutput::new(&wgpu));
        Self::create(wgpu, window_output)
    }

    /// Create a headless Runtime without a window surface.
    /// Used for offline rendering (e.g. non-regression tests, image export).
    pub fn new_headless() -> Self {
        let wgpu = pollster::block_on(WgpuContext::new_headless());
        Self::create(wgpu, None)
    }

    /// Create a Runtime that shares an existing wgpu device/queue/adapter.
    /// Used to share GPU resources with an external renderer (e.g. Blitz/Vello).
    pub fn new_from_existing(
        adapter: wgpu::Adapter,
        device: wgpu::Device,
        queue: wgpu::Queue,
    ) -> Self {
        let wgpu = WgpuContext::new_from_existing(adapter, device, queue);
        Self::create(wgpu, None)
    }

    fn create(wgpu: WgpuContext, window_output: Option<WindowOutput>) -> Self {
        let mut internal_variables = Blackboard::default();
        internal_variables.set(
            "delta_time".to_owned(),
            Variable {
                name: "Delta Time".to_owned(),
                content: Box::new(Float {
                    data: FloatData(0.0),
                    metadata: FloatMetadata::default(),
                }),
                version: 0,
            },
        );
        internal_variables.set(
            "frame_index".to_owned(),
            Variable {
                name: "Frame Index".to_owned(),
                content: Box::new(Int {
                    data: IntData(0),
                    metadata: IntMetadata::default(),
                }),
                version: 0,
            },
        );

        let graph_desc = RuntimeGraphDescBuilder::default().build();
        let graph = RuntimeGraph::new(&wgpu, &graph_desc).unwrap(); // Empty graph can't fail

        Self {
            graph,
            blackboard: Blackboard::default(),
            internal_variables,
            wgpu,
            window_output,
            output_node_id: None,
            texture_pool: TexturePool::default(),
            image_library: ImageLibrary::default(),
            node_caches: HashMap::new(),
            resource_store: ResourceStore::default(),
            mipmap_generator: MipmapGenerator::default(),
            last_render_time: 0.,
        }
    }

    /// Reset the runtime to a clean state, reusing the existing wgpu context.
    /// Clears the graph, blackboard, variables, caches, and optionally the texture pool
    /// and image library (for fair benchmarking).
    /// See `ISF Non-Regression Test Infrastructure.md`.
    pub fn reset(&mut self, reset_gpu_caches: bool) {
        let graph_desc = RuntimeGraphDescBuilder::default().build();
        self.graph = RuntimeGraph::new(&self.wgpu, &graph_desc).unwrap(); // TODO should be set to None
        self.blackboard = Blackboard::default();
        self.internal_variables = Blackboard::default();
        // TODO this code is duplicated
        self.internal_variables.set(
            "delta_time".to_owned(),
            Variable {
                name: "Delta Time".to_owned(),
                content: Box::new(Float {
                    data: FloatData(0.0),
                    metadata: FloatMetadata::default(),
                }),
                version: 0,
            },
        );
        self.internal_variables.set(
            "frame_index".to_owned(),
            Variable {
                name: "Frame Index".to_owned(),
                content: Box::new(Int {
                    data: IntData(0),
                    metadata: IntMetadata::default(),
                }),
                version: 0,
            },
        );
        self.output_node_id = None;
        self.node_caches.clear();
        self.last_render_time = 0.;
        if reset_gpu_caches {
            self.resource_store = ResourceStore::default();
            self.mipmap_generator = MipmapGenerator::default();
            self.texture_pool = TexturePool::default();
            self.image_library = ImageLibrary::default();
        }
    }

    pub fn resize(&mut self, new_window_size: ImageSize) {
        self.wgpu.resize(new_window_size);
        self.texture_pool.clear(); // We probably won't need any of those textures at the old resolution anymore
    }

    // TODO we should not expose wgpu
    pub fn wgpu(&self) -> &WgpuContext {
        &self.wgpu
    }

    pub fn texture_pool_mut(&mut self) -> &mut TexturePool {
        &mut self.texture_pool
    }

    pub fn mipmap_generator_mut(&mut self) -> &mut MipmapGenerator {
        &mut self.mipmap_generator
    }

    /// Get a GPU texture from an ImageData, using this runtime's GPU resources.
    pub fn as_gpu_texture(
        &mut self,
        image_data: &ImageData,
    ) -> Result<crate::gpu::texture_pool::PooledTexture> {
        image_data.as_gpu_texture(
            &self.wgpu,
            &mut self.texture_pool,
            &mut self.mipmap_generator,
        )
    }

    pub fn blackboard(&self) -> &Blackboard {
        &self.blackboard
    }

    pub fn blackboard_mut(&mut self) -> &mut Blackboard {
        &mut self.blackboard
    }

    #[instrument]
    pub fn set_runtime_graph(
        &mut self,
        desc: &RuntimeGraphDesc,
        output_node_id: RuntimeNodeId,
    ) -> Result<()> {
        let graph = RuntimeGraph::new(&self.wgpu, desc)?;
        self.graph = graph;
        self.output_node_id = Some(output_node_id);
        self.texture_pool.clear(); // Make sure we dont't keep too many textures alive if the new runtime graph requires less/different textures than the old one. It's okay to recreate some textures during runtime graph creation time, since it should't happen live during a show anyways.
        self.node_caches.clear();
        self.resource_store = ResourceStore::new(&desc.resources);
        Ok(())
    }

    // See `Wgpu Error Handling.md`
    fn recover_from_device_loss(&mut self) -> Result<()> {
        self.wgpu.recreate_device()?;
        if self.wgpu.surface.is_some() {
            self.window_output = Some(WindowOutput::new(&self.wgpu));
        }
        self.texture_pool.clear();
        self.node_caches.clear();
        self.image_library = ImageLibrary::default();
        self.resource_store = ResourceStore::default();
        self.mipmap_generator = MipmapGenerator::default();
        self.graph =
            RuntimeGraph::new(&self.wgpu, &RuntimeGraphDescBuilder::default().build()).unwrap(); // Empty graph can't fail
        self.output_node_id = None;
        Ok(())
    }

    #[instrument]
    pub fn update(&mut self, preview_rect: &PreviewRect) -> Result<()> {
        // TODO update() should not be called by the app, we should handle our own update loops to serve each output whenever it needs, maybe on different schedules
        let render_size = ImageSize {
            width: preview_rect.w as u32,
            height: preview_rect.h as u32,
        };

        self.update_date();

        // Render and present output
        if self.output_node_id.is_some() {
            let image_data = self.render(render_size)?;
            if let Some(window_output) = &mut self.window_output {
                let texture = image_data.as_gpu_texture(
                    &self.wgpu,
                    &mut self.texture_pool,
                    &mut self.mipmap_generator,
                )?;
                window_output.present(
                    &self.wgpu,
                    preview_rect,
                    texture.create_view(&Default::default()),
                );
            }
        }

        self.image_library.maybe_cleanup();

        // Must update time after rendering, because on the first frame time and delta time should be 0 (as per the ISF spec)
        self.advance_one_frame();
        Ok(())
    }

    /// Render the current graph and return the output image data.
    /// Does NOT present to a window or update time — the caller controls time explicitly (e.g. by calling `advance_one_frame()`).
    /// See `Device Loss Check in render().md`.
    pub fn render(&mut self, render_size: ImageSize) -> Result<ImageData> {
        if let Some(error) = self.wgpu.take_device_lost_error() {
            self.recover_from_device_loss()?;
            return Err(error.into());
        }
        // Catch errors left over from a previous frame (e.g. async validation errors
        // produced after the previous render() returned).
        if let Some(error) = self.wgpu.take_uncaptured_error() {
            return Err(error.into());
        }

        // Actual execution
        self.execute_graph(render_size)?;

        // Catch errors produced during this frame's execution (e.g. invalid pipeline in a draw call).
        if let Some(error) = self.wgpu.take_uncaptured_error() {
            return Err(error.into());
        }

        let node_id = self.output_node_id.as_ref().ok_or("No output node set")?;
        let idx = self
            .graph
            .index_of(node_id)
            .ok_or_else(|| format!("Output node {node_id:?} not found in graph"))?;
        let node_output = self
            .node_caches
            .get(&idx)
            .ok_or_else(|| format!("Output for node {node_id:?} not found in cache"))?;
        let RuntimeData::Image(image_data) = &node_output.data else {
            return Err(
                format!("Output node {node_id:?} should produce an Image, not a buffer").into(),
            );
        };
        Ok(image_data.clone())
    }

    /// Convert an ImageData to an RGBA8 image, using this runtime's GPU resources.
    /// Downloads from GPU if the ImageData only has a GPU texture.
    pub fn to_cpu_image_rgba8(&mut self, image_data: &ImageData) -> Result<image::RgbaImage> {
        image_data.to_cpu_image_rgba8(
            &self.wgpu,
            &mut self.texture_pool,
            &mut self.mipmap_generator,
        )
    }

    /// Set the `/Coollab/time` variable to a specific value.
    pub fn set_time(&mut self, time: f32) {
        self.blackboard
            .get_mut("/Coollab/time")
            .unwrap()
            .content
            .as_any_mut()
            .downcast_mut::<Float>()
            .unwrap()
            .data
            .0 = time;
        self.blackboard.bump_version("/Coollab/time");
        self.last_render_time = time;
        // TODO should also update delta_time
    }

    /// Advance time by one fixed timestep (0.016s) and increment frame_index.
    pub fn advance_one_frame(&mut self) {
        self.update_time();
    }

    /// Execute all nodes in the graph without presenting or updating time.
    fn execute_graph(&mut self, render_size: ImageSize) -> Result<()> {
        // Execute all nodes in topological order, skipping cached ones
        let mut encoder: Option<wgpu::CommandEncoder> = None; // TODO if we want subgraphs to use that same encoder too, we should probably move the creation / flush of the encoder to the nodes themselves. There is a risk that we forget, but its a bit more optimized. Also avoids nodes like LoadImage to even check that since they don't depend on anything

        // Clone execution order to release the immutable borrow of self.graph,
        // allowing us to get &mut node for execute() later in the loop.
        let execution_order = self.graph.execution_order().to_vec();

        for &node_idx in &execution_order {
            // Phase 1: Immutable reads from self.graph (version check, kind, flush decision)
            let current_version;
            let node_kind;
            let needs_flush;
            {
                let node = self.graph.node(node_idx);
                let version_ctx = VersionContext {
                    blackboard: &self.blackboard,
                    internal_variables: &self.internal_variables,
                    node_outputs: &self.node_caches,
                    id_to_index: self.graph.id_to_index_map(),
                    render_size,
                    image_library: &self.image_library,
                    resource_store: &self.resource_store,
                };
                current_version = node.version(&version_ctx)?;
                node_kind = node.kind();
                needs_flush = node_kind == NodeKind::Cpu
                    && encoder.is_some()
                    && self
                        .graph
                        .dependencies(node_idx)
                        .any(|dep_idx| self.graph.node(dep_idx).kind() == NodeKind::Gpu);
            }
            // All immutable borrows of self.graph are dropped here

            let should_execute = match (&current_version, self.node_caches.get(&node_idx)) {
                (_, None) => true,
                (NodeVersion::NeverChanges, Some(_)) => false,
                (NodeVersion::AlwaysChanges, _) => true,
                (NodeVersion::DependsOn(v), Some(cached)) => *v != cached.version,
            };

            if !should_execute {
                continue;
            }

            // Read label before mutable borrow (label() is &self, execute() is &mut self)
            let label = self.graph.node(node_idx).label().to_owned();
            debug!("Executing node {node_idx:?} ({label})");

            if needs_flush {
                self.wgpu.queue.submit([encoder.take().unwrap().finish()]);
            }

            if node_kind == NodeKind::Gpu && encoder.is_none() {
                encoder = Some(self.wgpu.device.create_command_encoder(
                    &wgpu::CommandEncoderDescriptor {
                        label: Some("RuntimeGraph encoder"),
                    },
                ));
            }

            // Phase 2: Mutable access for execution
            // Use split borrow to get &mut node and &id_to_index from disjoint fields of self.graph
            let previous_version = self
                .node_caches
                .get(&node_idx)
                .map(|c| c.version)
                .unwrap_or(0);

            let (node, id_to_index) = self.graph.node_mut_with_id_map(node_idx);
            let mut ctx = ExecutionContext {
                wgpu: &self.wgpu,
                blackboard: &self.blackboard,
                internal_variables: &self.internal_variables,
                node_outputs: &mut self.node_caches,
                id_to_index,
                render_size,
                encoder: &mut encoder,
                texture_pool: &mut self.texture_pool,
                image_library: &mut self.image_library,
                resource_store: &mut self.resource_store,
                mipmap_generator: &mut self.mipmap_generator,
            };

            let data = node
                .execute(&mut ctx)
                .map_err(|e| format!("Operation \"{label}\" failed: {e}"))?; // TODO should we really stop the whole execution here? Or just log an error and use dummy data instead? Actually might be ok since errors should be fixed by the user at edition time (pb: what if we have a switcher node and don't realise that one subgraph has been broken (e.g. image not found?) Maybe we should have a way to run through all branches to make sure they all execute successfully)
            let version = match current_version {
                NodeVersion::NeverChanges => 0,
                NodeVersion::DependsOn(v) => v,
                NodeVersion::AlwaysChanges => previous_version + 1,
            };
            self.node_caches
                .insert(node_idx, NodeOutput { data, version });
        }

        // Flush any remaining GPU work
        if encoder.is_some() {
            self.wgpu.queue.submit([encoder.take().unwrap().finish()]);
        }

        self.image_library.maybe_cleanup();

        Ok(())
    }

    #[instrument]
    fn update_time(&mut self) {
        // TODO make a method on blackboard to access the content of a specific type
        let time_is_paused = self
            .blackboard
            .get_mut("/Coollab/time_is_paused")
            .unwrap()
            .content
            .as_any_mut()
            .downcast_mut::<Bool>()
            .unwrap()
            .data
            .0
            != 0;
        if !time_is_paused {
            self.blackboard
                .get_mut("/Coollab/time")
                .unwrap()
                .content
                .as_any_mut()
                .downcast_mut::<Float>()
                .unwrap()
                .data
                .0 += 0.016; // TODO use real delta time
            self.blackboard.bump_version("/Coollab/time");
            self.internal_variables
                .get_mut("frame_index") // TODO how do we keep frame_index in sync with time? e.g. if users go back in time? Having both variables in the blackboard is annoying because then users have to change both via OSC. Maybe we cheat with frame_index and compute it as time / 0.016. Or we accept that frame_index is supposed to just be an "id" to differentiate each frame, and that it never resets when the time resets. Time-based shouldn't use frame_index anyways. I wonder what the use cases are for frame_index
                .unwrap()
                .content
                .as_any_mut()
                .downcast_mut::<Int>()
                .unwrap()
                .data
                .0 += 1; // TODO we should update it whenever we render, even if time is paused. And we should not reset it when recreating the Runtime, just like Time is not reset
            self.internal_variables.bump_version("frame_index");
        }

        let new_time = self
            .blackboard
            .get_mut("/Coollab/time")
            .unwrap()
            .content
            .as_any_mut()
            .downcast_mut::<Float>()
            .unwrap()
            .data
            .0;
        let delta_time = new_time - self.last_render_time;
        self.internal_variables
            .get_mut("delta_time")
            .unwrap()
            .content
            .as_any_mut()
            .downcast_mut::<Float>()
            .unwrap()
            .data
            .0 = delta_time;
        if delta_time != 0.0 {
            self.internal_variables.bump_version("delta_time");
        }
        self.last_render_time = new_time;
    }

    /// Update the DATE variable from the real wall clock.
    /// Called before each render so shaders always see the current date/time,
    /// regardless of whether simulation time is paused.
    pub fn update_date(&mut self) {
        if let Some(date_var) = self.blackboard.get_mut("/Coollab/date") {
            let now = chrono::Local::now();
            let seconds_in_day = chrono::Timelike::num_seconds_from_midnight(&now) as f32
                + chrono::Timelike::nanosecond(&now) as f32 / 1_000_000_000.0;
            let vec4 = date_var
                .content
                .as_any_mut()
                .downcast_mut::<Vec4>()
                .unwrap();
            vec4.data.0.x = chrono::Datelike::year(&now) as f32;
            vec4.data.0.y = chrono::Datelike::month(&now) as f32;
            vec4.data.0.z = chrono::Datelike::day(&now) as f32;
            vec4.data.0.w = seconds_in_day;
            self.blackboard.bump_version("/Coollab/date");
        }
    }
}
