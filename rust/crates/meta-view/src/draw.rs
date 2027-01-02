//! Drawing with `wgpu`.

use std::sync::OnceLock;

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3};
use image::RgbaImage;
use thiserror::Error;
use wgpu::util::DeviceExt;

use crate::{Camera, Scene};

/// The format of a drawn view. Its colours are as the screen wants them, not linear.
pub const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// Pictures are not larger than this, as they are drawn at twice their size.
const LARGEST_PICTURE: u32 = 4096;

#[derive(Clone, Debug, PartialEq, Error)]
pub enum ViewError {
    #[error("there is no usable graphics: {0}; update the graphics driver")]
    NoGraphics(String),
    #[error(
        "a picture of {} × {} pixels is too large; make it at most {most} wide and high",
        size[0], size[1]
    )]
    TooLarge { size: [u32; 2], most: u32 },
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct BallData {
    centre: Vec3,
    radius: f32,
    colour: [f32; 3],
    outlined: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct StickData {
    from: Vec3,
    radius: f32,
    to: Vec3,
    unused: f32,
    /// Red, green, blue and an unused number.
    colours: [[f32; 4]; 2],
}

/// The same as `Seen` in the shader.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Seen {
    turn: [[f32; 4]; 4],
    centre: [f32; 4],
    background: [f32; 4],
    frame: [f32; 4],
}

/// Instances on the graphics card, and their number.
struct Instances {
    data: Option<wgpu::Buffer>,
    count: u32,
}

/// The pictures that one view needs, all of the same size.
struct Target {
    size: [u32; 2],
    /// Drawn at twice the size, if the card can do that.
    large: Option<(wgpu::TextureView, wgpu::BindGroup)>,
    depth: wgpu::TextureView,
    drawn: wgpu::Texture,
    view: wgpu::TextureView,
}

/// Draws one scene into any number of views.
pub struct Renderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    balls: wgpu::RenderPipeline,
    sticks: wgpu::RenderPipeline,
    halve: wgpu::RenderPipeline,
    ball_data: Instances,
    stick_data: Instances,
    /// Middle and reach of the scene.
    extent: (Vec3, f32),
    views: Vec<Option<Target>>,
}

impl Renderer {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let source = wgpu::ShaderSource::Wgsl(include_str!("scene.wgsl").into());
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("scene"),
            source,
        });
        let ball = wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4];
        let stick = wgpu::vertex_attr_array![
            0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x4
        ];
        Self {
            device: device.clone(),
            queue: queue.clone(),
            balls: instances_pipeline::<BallData>(device, &shader, "ball", &ball),
            sticks: instances_pipeline::<StickData>(device, &shader, "stick", &stick),
            halve: pipeline(
                device,
                &shader,
                ["whole_screen", "mean_of_four"],
                &[],
                false,
            ),
            ball_data: Instances::new::<BallData>(device, &[]),
            stick_data: Instances::new::<StickData>(device, &[]),
            extent: (Vec3::ZERO, 1.0),
            views: Vec::new(),
        }
    }

    /// Replaces what all views show.
    pub fn set_scene(&mut self, scene: &Scene) {
        let balls: Vec<BallData> = scene
            .balls
            .iter()
            .map(|ball| BallData {
                centre: ball.centre,
                radius: ball.radius,
                colour: ball.colour,
                outlined: if ball.outlined { 1.0 } else { 0.0 },
            })
            .collect();
        let sticks: Vec<StickData> = scene
            .sticks
            .iter()
            .map(|stick| StickData {
                from: stick.from,
                radius: stick.radius,
                to: stick.to,
                unused: 0.0,
                colours: stick.colours.map(|[r, g, b]| [r, g, b, 0.0]),
            })
            .collect();
        self.ball_data = Instances::new(&self.device, &balls);
        self.stick_data = Instances::new(&self.device, &sticks);
        self.extent = scene.extent();
    }

    /// Draws a view, in pixels of the screen. The views are numbered from 0.
    ///
    /// A size that the graphics card cannot draw is reduced to the largest it can.
    pub fn draw(
        &mut self,
        view: usize,
        camera: &Camera,
        size: [u32; 2],
        background: [f32; 3],
    ) -> &wgpu::TextureView {
        &self.draw_target(view, camera, size, Some(background)).view
    }

    fn draw_target(
        &mut self,
        view: usize,
        camera: &Camera,
        size: [u32; 2],
        background: Option<[f32; 3]>,
    ) -> &Target {
        let most = self.device.limits().max_texture_dimension_2d;
        let size = size.map(|pixels| pixels.clamp(1, most));
        if self.views.len() <= view {
            self.views.resize_with(view + 1, || None);
        }
        let target = match self.views[view].take() {
            Some(target) if target.size == size => target,
            _ => Target::new(&self.device, &self.halve, size),
        };

        let seen = self.seen(camera, size, background);
        let uniform = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("camera"),
                contents: bytemuck::bytes_of(&seen),
                usage: wgpu::BufferUsages::UNIFORM,
            });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        {
            let drawn_on = target.large.as_ref().map_or(&target.view, |(view, _)| view);
            let empty = match background {
                Some([r, g, b]) => [r, g, b, 1.0],
                None => [0.0; 4],
            };
            let mut pass = begin_pass(&mut encoder, drawn_on, Some(&target.depth), empty);
            for (pipeline, instances) in [
                (&self.balls, &self.ball_data),
                (&self.sticks, &self.stick_data),
            ] {
                let Some(data) = &instances.data else {
                    continue;
                };
                let group = bind(&self.device, pipeline, uniform.as_entire_binding());
                pass.set_pipeline(pipeline);
                pass.set_bind_group(0, &group, &[]);
                pass.set_vertex_buffer(0, data.slice(..));
                pass.draw(0..4, 0..instances.count);
            }
        }
        if let Some((_, large)) = &target.large {
            let mut pass = begin_pass(&mut encoder, &target.view, None, [0.0; 4]);
            pass.set_pipeline(&self.halve);
            pass.set_bind_group(0, large, &[]);
            pass.draw(0..4, 0..1);
        }
        self.queue.submit([encoder.finish()]);
        self.views[view].insert(target)
    }

    fn seen(&self, camera: &Camera, size: [u32; 2], background: Option<[f32; 3]>) -> Seen {
        let (middle, reach) = self.extent;
        let depth = (camera.turn * (middle - camera.centre)).z;
        let [x, y, z] = camera.centre.to_array();
        let [r, g, b] = background.unwrap_or_default();
        Seen {
            turn: Mat4::from_quat(camera.turn).to_cols_array_2d(),
            centre: [x, y, z, 0.0],
            background: [r, g, b, if background.is_some() { 1.0 } else { 0.0 }],
            frame: [
                1.0 / camera.half_height,
                size[0] as f32 / size[1] as f32,
                depth,
                1.02 * reach,
            ],
        }
    }

    /// Reads a drawn view back from the graphics card.
    fn read(&self, target: &wgpu::Texture) -> Result<RgbaImage, ViewError> {
        let failed = |e: &dyn std::fmt::Display| ViewError::NoGraphics(e.to_string());
        let size = target.size();
        let row = (4 * size.width).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("picture"),
            size: u64::from(row) * u64::from(size.height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            target.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: None,
                },
            },
            size,
        );
        self.queue.submit([encoder.finish()]);
        let (sender, receiver) = std::sync::mpsc::channel();
        buffer
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                // The receiver waits below.
                let _ = sender.send(result);
            });
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| failed(&e))?;
        receiver
            .recv()
            .map_err(|e| failed(&e))?
            .map_err(|e| failed(&e))?;
        let data = buffer
            .slice(..)
            .get_mapped_range()
            .map_err(|e| failed(&e))?;
        Ok(RgbaImage::from_fn(size.width, size.height, |x, y| {
            let at = (y * row + 4 * x) as usize;
            let mut pixel = [data[at], data[at + 1], data[at + 2], data[at + 3]];
            // The mean of four pixels is darker by what was empty; files want the plain colour.
            let alpha = u32::from(pixel[3]).max(1);
            for channel in &mut pixel[..3] {
                *channel = ((u32::from(*channel) * 255 + alpha / 2) / alpha).min(255) as u8;
            }
            image::Rgba(pixel)
        }))
    }
}

impl Instances {
    fn new<T: Pod>(device: &wgpu::Device, instances: &[T]) -> Self {
        let data = (!instances.is_empty()).then(|| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("instances"),
                contents: bytemuck::cast_slice(instances),
                usage: wgpu::BufferUsages::VERTEX,
            })
        });
        Self {
            data,
            count: instances.len() as u32,
        }
    }
}

impl Target {
    fn new(device: &wgpu::Device, halve: &wgpu::RenderPipeline, size: [u32; 2]) -> Self {
        let texture = |[width, height]: [u32; 2], format, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some("view"),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: usage | wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            })
        };
        let twice = size.map(|pixels| 2 * pixels);
        let most = device.limits().max_texture_dimension_2d;
        let large = (twice[0] <= most && twice[1] <= most).then(|| {
            let view = texture(twice, FORMAT, wgpu::TextureUsages::TEXTURE_BINDING)
                .create_view(&Default::default());
            let group = bind(device, halve, wgpu::BindingResource::TextureView(&view));
            (view, group)
        });
        let depth_size = if large.is_some() { twice } else { size };
        let readable = wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC;
        let drawn = texture(size, FORMAT, readable);
        Self {
            size,
            large,
            depth: texture(depth_size, DEPTH, wgpu::TextureUsages::empty())
                .create_view(&Default::default()),
            view: drawn.create_view(&Default::default()),
            drawn,
        }
    }
}

fn instances_pipeline<T>(
    device: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    name: &str,
    attributes: &[wgpu::VertexAttribute],
) -> wgpu::RenderPipeline {
    let layout = wgpu::VertexBufferLayout {
        array_stride: size_of::<T>() as u64,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes,
    };
    let (corner, pixel) = (format!("{name}_corner"), format!("{name}_pixel"));
    pipeline(device, shader, [&corner, &pixel], &[Some(layout)], true)
}

fn pipeline(
    device: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    [vertex, fragment]: [&str; 2],
    buffers: &[Option<wgpu::VertexBufferLayout>],
    with_depth: bool,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(vertex),
        layout: None,
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some(vertex),
            compilation_options: Default::default(),
            buffers,
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleStrip,
            ..Default::default()
        },
        depth_stencil: with_depth.then(|| wgpu::DepthStencilState {
            format: DEPTH,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::Less),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some(fragment),
            compilation_options: Default::default(),
            targets: &[Some(FORMAT.into())],
        }),
        multiview_mask: None,
        cache: None,
    })
}

/// A group of the one thing that a pipeline reads besides its instances.
fn bind(
    device: &wgpu::Device,
    pipeline: &wgpu::RenderPipeline,
    resource: wgpu::BindingResource,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource,
        }],
    })
}

fn begin_pass<'a>(
    encoder: &'a mut wgpu::CommandEncoder,
    view: &wgpu::TextureView,
    depth: Option<&wgpu::TextureView>,
    empty: [f32; 4],
) -> wgpu::RenderPass<'a> {
    let [r, g, b, a] = empty.map(f64::from);
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: None,
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color { r, g, b, a }),
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: depth.map(|view| wgpu::RenderPassDepthStencilAttachment {
            view,
            depth_ops: Some(wgpu::Operations {
                load: wgpu::LoadOp::Clear(1.0),
                store: wgpu::StoreOp::Discard,
            }),
            stencil_ops: None,
        }),
        ..Default::default()
    })
}

/// Draws a scene without a window. Without a background, empty pixels are see-through.
pub fn picture(
    scene: &Scene,
    camera: &Camera,
    size: [u32; 2],
    background: Option<[f32; 3]>,
) -> Result<RgbaImage, ViewError> {
    static GRAPHICS: OnceLock<Result<(wgpu::Device, wgpu::Queue), ViewError>> = OnceLock::new();
    let (device, queue) = GRAPHICS
        .get_or_init(|| pollster::block_on(graphics()))
        .as_ref()
        .map_err(Clone::clone)?;
    let most = LARGEST_PICTURE.min(device.limits().max_texture_dimension_2d);
    if size.iter().any(|&pixels| pixels > most) {
        return Err(ViewError::TooLarge { size, most });
    }
    let mut renderer = Renderer::new(device, queue);
    renderer.set_scene(scene);
    let drawn = renderer
        .draw_target(0, camera, size, background)
        .drawn
        .clone();
    renderer.read(&drawn)
}

async fn graphics() -> Result<(wgpu::Device, wgpu::Queue), ViewError> {
    let failed = |e: &dyn std::fmt::Display| ViewError::NoGraphics(e.to_string());
    let instance = wgpu::Instance::default();
    let adapter = instance
        .request_adapter(&Default::default())
        .await
        .map_err(|e| failed(&e))?;
    let wanted = wgpu::DeviceDescriptor {
        // A computer that can do less than usual is enough.
        required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
        ..Default::default()
    };
    adapter
        .request_device(&wanted)
        .await
        .map_err(|e| failed(&e))
}
