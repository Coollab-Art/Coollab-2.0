Waiting for the this wgpu issue to be able to get underlying texture handle: https://github.com/gfx-rs/wgpu/issues/4067
This already works for Vulkan! But to make Spout work for Vulkan is possible but there's a bit of integration work (https://github.com/leadedge/Spout2/issues/69#issuecomment-2148837902)
Or we can just wait for wgpu to also give access to Dx12 textures

```rust
unsafe {
	println!(
		"{:#?}",
		wgpu::Texture::as_hal::<wgpu::hal::api::Vulkan>(&img_texture)
			.unwrap()
			.raw_handle(),
	);
}
```
EDIT: there seems to be a SpoutVulkan now! https://github.com/leadedge/SpoutVulkan
https://github.com/leadedge/Spout2/issues/127