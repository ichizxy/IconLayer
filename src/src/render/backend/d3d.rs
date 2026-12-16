//! D3D11 compute on the flat part of a large surface. The CPU draws the rim,
//! corners and shadows while the driver copies the finished interior back.
//! No HWND, capture API, theme or user selection crosses this boundary.
use std::{mem::MaybeUninit, time::Instant};
use ui_core::{
    Rect,
    material::{Backend, BackendError, Background, Draw, Renderer, Target, tint_row},
};
use windows::{
    Win32::{
        Foundation::HMODULE,
        Graphics::{
            Direct3D::{
                D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0, D3D_SRV_DIMENSION_BUFFER,
            },
            Direct3D11::*,
            Dxgi::Common::DXGI_FORMAT_R32_UINT,
        },
    },
    core::Result,
};

type Command<'a> = Draw<'a, Background<'a>>;

// Round allocations up, but never allocate proportional to the virtual
// desktop. A very large pane still has the normal tiled CPU path.
const MAX_PIXELS: usize = 2 * 1024 * 1024;
const MIN_PIXELS: usize = 128 * 1024;

fn width(r: Rect) -> usize {
    (r.right - r.left) as usize
}
fn height(r: Rect) -> usize {
    (r.bottom - r.top) as usize
}

pub(super) fn interior(draw: &Command<'_>) -> Option<Rect> {
    let min = match draw.background {
        Some((Background::Underlay { .. }, _)) => MIN_PIXELS,
        None => MIN_PIXELS * 4,
        Some((Background::Fog(_), _)) => return None,
    };
    let r = draw.contour.bounds;
    let band = draw
        .edge
        .width
        .max(draw.edge.bevel.map_or(0, |b| b.width))
        .max(0);
    // Above and below the curved corners, leave the full radius to the
    // distance field. The vertical straight edges only need the stroke.
    let cap = draw.contour.radius.max(band);
    let area = draw.area.intersection(Rect {
        left: r.left + band,
        right: r.right - band,
        top: r.top + cap,
        bottom: r.bottom - cap,
    })?;
    (min..=MAX_PIXELS)
        .contains(&(width(area) * height(area)))
        .then_some(area)
}

pub(in crate::render) struct Glass {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    buffers: Option<Buffers>,
    scratch: Vec<u64>,
    choices: [Choice; 2],
}

// Compare alternating real paints, never render an extra frame to benchmark.
// A plain panel and filtered glass have very different CPU costs. Require a
// margin over noise, including both transfers and the wait on the readback.
#[derive(Clone, Copy)]
enum Choice {
    Probe {
        count: usize,
        samples: [[u64; 5]; 2],
    },
    Cpu,
    Gpu,
}

impl Choice {
    fn new(auto: bool) -> Self {
        if auto {
            Self::Probe {
                count: 0,
                samples: [[0; 5]; 2],
            }
        } else {
            Self::Gpu
        }
    }
    fn record(&mut self, nanos_per_kpixel: u64) {
        let Self::Probe { count, samples } = self else {
            return;
        };
        // Discard the first pair (buffer allocation and pipeline warm-up).
        if *count >= 2 {
            samples[*count % 2][*count / 2 - 1] = nanos_per_kpixel;
        }
        *count += 1;
        if *count == 12 {
            for row in samples.iter_mut() {
                row.sort_unstable();
            }
            let faster = samples[1][2] * 100 < samples[0][2] * 95;
            *self = if faster { Self::Gpu } else { Self::Cpu };
        }
    }
}

struct Buffers {
    capacity: usize,
    input: ID3D11Buffer,
    output: ID3D11Buffer,
    staging: ID3D11Buffer,
}

impl Buffers {
    fn new(device: &ID3D11Device, ctx: &ID3D11DeviceContext, capacity: usize) -> Result<Self> {
        let buffer = |n, usage, bind, access| -> Result<ID3D11Buffer> {
            let mut b = None;
            unsafe {
                device.CreateBuffer(
                    &D3D11_BUFFER_DESC {
                        ByteWidth: n * 4,
                        Usage: usage,
                        BindFlags: bind,
                        CPUAccessFlags: access,
                        ..Default::default()
                    },
                    None,
                    Some(&mut b),
                )?
            };
            Ok(b.unwrap())
        };
        // Input holds two full-resolution patches and one reduced texture,
        // plus a short header and the three scanline tables.
        let n = capacity as u32;
        let input = buffer(
            n * 3,
            D3D11_USAGE_DYNAMIC,
            D3D11_BIND_SHADER_RESOURCE.0 as u32,
            D3D11_CPU_ACCESS_WRITE.0 as u32,
        )?;
        let output = buffer(
            n,
            D3D11_USAGE_DEFAULT,
            D3D11_BIND_UNORDERED_ACCESS.0 as u32,
            0,
        )?;
        let staging = buffer(n, D3D11_USAGE_STAGING, 0, D3D11_CPU_ACCESS_READ.0 as u32)?;
        let mut srv = None;
        let mut uav = None;
        unsafe {
            device.CreateShaderResourceView(
                &input,
                Some(&D3D11_SHADER_RESOURCE_VIEW_DESC {
                    Format: DXGI_FORMAT_R32_UINT,
                    ViewDimension: D3D_SRV_DIMENSION_BUFFER,
                    Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
                        Buffer: D3D11_BUFFER_SRV {
                            Anonymous1: Default::default(),
                            Anonymous2: D3D11_BUFFER_SRV_1 { NumElements: 3 * n },
                        },
                    },
                }),
                Some(&mut srv),
            )?;
            device.CreateUnorderedAccessView(
                &output,
                Some(&D3D11_UNORDERED_ACCESS_VIEW_DESC {
                    Format: DXGI_FORMAT_R32_UINT,
                    ViewDimension: D3D11_UAV_DIMENSION_BUFFER,
                    Anonymous: D3D11_UNORDERED_ACCESS_VIEW_DESC_0 {
                        Buffer: D3D11_BUFFER_UAV {
                            NumElements: n,
                            ..Default::default()
                        },
                    },
                }),
                Some(&mut uav),
            )?;
            ctx.CSSetShaderResources(0, Some(&[srv]));
            ctx.CSSetUnorderedAccessViews(0, 1, Some(&uav), None);
        }
        Ok(Self {
            capacity,
            input,
            output,
            staging,
        })
    }
}

impl Glass {
    pub(super) fn open(auto: bool) -> Result<Self> {
        let (mut device, mut context, mut shader) = (None, None, None);
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_FLAG(0),
                Some(&[D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
            let device = device.unwrap();
            let context = context.unwrap();
            device.CreateComputeShader(
                include_bytes!(concat!(env!("OUT_DIR"), "/glass.cso")),
                None,
                Some(&mut shader),
            )?;
            context.CSSetShader(shader.as_ref(), None);
            Ok(Self {
                device,
                context,
                buffers: None,
                scratch: Vec::new(),
                choices: [Choice::new(auto); 2],
            })
        }
    }

    fn compose(&mut self, target: Target<'_>, draw: Command<'_>, area: Rect) -> Result<()> {
        let (w, h) = (width(area), height(area));
        let pixels = w * h;
        let offset = |bounds: Rect| {
            (area.top - bounds.top) as usize * width(bounds) + (area.left - bounds.left) as usize
        };
        let start = offset(target.bounds);
        let stride = width(target.bounds);
        let (light, clear, weight) = match draw.background {
            Some((Background::Underlay { texture, clear }, weight)) => {
                let (xs, ys, mut rows) = texture.samples(area);
                let first = rows.next().unwrap();
                (Some((xs, ys, first, rows)), clear, weight)
            }
            None => (None, target.pixels[start], 0),
            _ => unreachable!(),
        };
        let mut base = 7 + h;
        let mut pitch = 0;
        if let Some((_, _, first, rows)) = &light {
            pitch = first.len();
            base += w + h + (rows.len() + 1) * pitch;
        }
        // Keep the full buffer addressable even if a driver speculates both
        // sides of the conditional load. Omit the transfer for a clear DIB.
        let flat = [clear; 256];
        let layered = target.pixels[start..].chunks(stride).take(h).any(|row| {
            row[..w]
                .chunks(flat.len())
                .any(|part| part != &flat[..part.len()])
        });
        let words = base + pixels * 2;
        let capacity = pixels.max(words.div_ceil(3)).next_power_of_two();
        if capacity > MAX_PIXELS {
            target.cpu(&mut self.scratch).draw_surface(draw);
            return Ok(());
        }
        let ctx = &self.context;
        if self.buffers.as_ref().is_none_or(|b| b.capacity < capacity) {
            self.buffers = Some(Buffers::new(&self.device, ctx, capacity)?);
        }
        let buffers = self.buffers.as_ref().unwrap();
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        // Write-discard memory may be write-combined. Never read it, and
        // never expose uninitialised bytes as initialized Rust integers.
        let data = unsafe {
            ctx.Map(
                &buffers.input,
                0,
                D3D11_MAP_WRITE_DISCARD,
                0,
                Some(&mut mapped),
            )?;
            std::slice::from_raw_parts_mut(mapped.pData.cast::<MaybeUninit<u32>>(), words)
        };
        data[..7].write_copy_of_slice(&[
            w as u32,
            h as u32,
            pitch as u32,
            clear,
            u32::from(weight),
            base as u32,
            layered as u32,
        ]);
        let fills = (area.top..area.bottom).map(|y| tint_row(draw.tint, draw.contour.bounds, y));
        for (slot, v) in data[7..].iter_mut().zip(fills) {
            slot.write(v);
        }
        if let Some((xs, ys, first, rows)) = light {
            for (slot, v) in data[7 + h..].iter_mut().zip(xs.chain(ys)) {
                slot.write(v);
            }
            for (slot, row) in data[7 + w + h * 2..base]
                .chunks_exact_mut(pitch)
                .zip(std::iter::once(first).chain(rows))
            {
                slot.write_copy_of_slice(row);
            }
        }
        let upload = |out: &mut [MaybeUninit<u32>], bounds: Rect, plane: &[u32]| {
            for (dst, src) in out
                .chunks_exact_mut(w)
                .zip(plane[offset(bounds)..].chunks(width(bounds)))
            {
                dst.write_copy_of_slice(&src[..w]);
            }
        };
        upload(
            &mut data[base..base + pixels],
            draw.foreground.bounds,
            draw.foreground.pixels,
        );
        if layered {
            upload(&mut data[base + pixels..], target.bounds, target.pixels);
        }
        unsafe {
            ctx.Unmap(&buffers.input, 0);
            ctx.Dispatch(w.div_ceil(16) as u32, h.div_ceil(16) as u32, 1);
            ctx.CopySubresourceRegion(
                &buffers.staging,
                0,
                0,
                0,
                0,
                &buffers.output,
                0,
                Some(&D3D11_BOX {
                    left: 0,
                    top: 0,
                    front: 0,
                    right: (pixels * 4) as u32,
                    bottom: 1,
                    back: 1,
                }),
            );
            ctx.Flush();
        }
        // The four strips are disjoint. Each still reads the original
        // backdrop for refraction and the same texture coordinates.
        let r = draw.area;
        let mid = Rect {
            top: area.top,
            bottom: area.bottom,
            ..r
        };
        let mut cpu = target.cpu(&mut self.scratch);
        for strip in [
            Rect {
                bottom: area.top,
                ..r
            },
            Rect {
                top: area.bottom,
                ..r
            },
            Rect {
                right: area.left,
                ..mid
            },
            Rect {
                left: area.right,
                ..mid
            },
        ] {
            if strip.left < strip.right && strip.top < strip.bottom {
                cpu.draw_surface(Draw {
                    area: strip,
                    ..draw
                });
            }
        }
        // The CPU continues drawing controls into the DIB immediately after
        // this call. A lost device here triggers the host's full-frame replay.
        let read = unsafe {
            ctx.Map(&buffers.staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            std::slice::from_raw_parts(mapped.pData.cast::<u32>(), pixels)
        };
        for (dst, src) in cpu.pixels[start..]
            .chunks_mut(stride)
            .zip(read.chunks_exact(w))
        {
            dst[..w].copy_from_slice(src);
        }
        unsafe { ctx.Unmap(&buffers.staging, 0) };
        #[cfg(test)]
        super::GPU_PATCHES.set(super::GPU_PATCHES.get() + 1);
        Ok(())
    }
}

#[cfg(test)]
mod tests;

impl Backend for Glass {
    fn draw(
        &mut self,
        target: Target<'_>,
        draw: Command<'_>,
    ) -> std::result::Result<(), BackendError> {
        let Some(area) = interior(&draw).and_then(|r| r.intersection(target.bounds)) else {
            target.cpu(&mut self.scratch).draw_surface(draw);
            return Ok(());
        };
        let index = usize::from(draw.background.is_some());
        let choice = self.choices[index];
        let start = matches!(choice, Choice::Probe { .. }).then(Instant::now);
        let gpu = match choice {
            Choice::Cpu => false,
            Choice::Gpu => true,
            Choice::Probe { count, .. } => count % 2 == 1,
        };
        if gpu {
            self.compose(target, draw, area)
                .map_err(|_| BackendError::Lost)?;
        } else {
            target.cpu(&mut self.scratch).draw_surface(draw);
        }
        if let Some(t) = start {
            self.choices[index].record(
                (t.elapsed().as_nanos() * 1000 / (width(area) * height(area)) as u128) as u64,
            );
            if matches!(self.choices[index], Choice::Cpu) {
                self.buffers = None;
                unsafe {
                    self.context.CSSetShaderResources(0, Some(&[None]));
                    self.context
                        .CSSetUnorderedAccessViews(0, 1, Some(&None), None);
                }
            }
        }
        Ok(())
    }
}
