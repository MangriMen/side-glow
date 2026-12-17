//! Reads capture zones back from the GPU and averages them into segment colors.

use super::average::{ChannelOrder, Pixels, average_segments};
use super::bars::{LINES, extract_columns, extract_rows, line_position};
use crate::glow::Rgb;
use anyhow::{Context as _, Result};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BOX, D3D11_CPU_ACCESS_READ, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_B8G8R8A8_UNORM_SRGB,
    DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R8G8B8A8_UNORM_SRGB, DXGI_SAMPLE_DESC,
};

/// Copies one capture zone into a reusable CPU-readable texture.
///
/// Only the zone is copied, not the whole frame, and the staging texture is created once
/// per zone size instead of on every frame.
///
/// Sampling is split in two so a frame's zones can all be copied before the first one is
/// read: `Map` waits for the GPU to finish the copy, and waiting after every zone would
/// serialize the copies.
#[derive(Default)]
pub struct ZoneSampler {
    staging: Option<Staging>,
    /// Layout of the zone copied by the last `copy_zone`, until it is read.
    copied: Option<CopiedZone>,
}

/// What was copied: its layout, and the segments to average, which are fixed when the zone
/// is copied so that a read that comes later (a late frame) can't mix them with a newer
/// picture rectangle.
struct CopiedZone {
    width: u32,
    height: u32,
    order: ChannelOrder,
    /// Segments along the zone, as fractions of the zone.
    spans: Vec<(f32, f32)>,
}

struct Staging {
    texture: ID3D11Texture2D,
    width: u32,
    height: u32,
    format: DXGI_FORMAT,
}

/// A capture zone inside the frame: `(x0, y0, x1, y1)`, end-exclusive.
pub type Zone = (u32, u32, u32, u32);

/// A CPU-readable texture of the given size, kept in `slot` and replaced when the size or the
/// format changes.
fn ensure_staging<'a>(
    slot: &'a mut Option<Staging>,
    device: &ID3D11Device,
    width: u32,
    height: u32,
    format: DXGI_FORMAT,
) -> Result<&'a ID3D11Texture2D> {
    let reusable = slot
        .as_ref()
        .is_some_and(|s| s.width == width && s.height == height && s.format == format);
    if !reusable {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
        };
        let mut texture = None;
        unsafe { device.CreateTexture2D(&raw const desc, None, Some(&raw mut texture)) }
            .context("creating staging texture")?;
        *slot = Some(Staging {
            texture: texture.context("CreateTexture2D returned no texture")?,
            width,
            height,
            format,
        });
    }
    Ok(&slot.as_ref().expect("staging was just created").texture)
}

impl ZoneSampler {
    /// Queues the copy of `zone` of `frame` into the staging texture. `spans` are the
    /// segments along the zone, as fractions of it.
    pub fn copy_zone(
        &mut self,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        frame: &ID3D11Texture2D,
        zone: Zone,
        spans: Vec<(f32, f32)>,
    ) -> Result<()> {
        self.copied = None;
        let (x0, y0, x1, y1) = zone;
        let (width, height) = (x1 - x0, y1 - y0);

        let mut frame_desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { frame.GetDesc(&raw mut frame_desc) };
        let order = channel_order(frame_desc.Format)
            .with_context(|| format!("unsupported frame format {:?}", frame_desc.Format))?;
        let staging = ensure_staging(&mut self.staging, device, width, height, frame_desc.Format)?;

        let region = D3D11_BOX {
            left: x0,
            top: y0,
            front: 0,
            right: x1,
            bottom: y1,
            back: 1,
        };
        unsafe {
            context.CopySubresourceRegion(staging, 0, 0, 0, 0, frame, 0, Some(&raw const region));
        }
        self.copied = Some(CopiedZone {
            width,
            height,
            order,
            spans,
        });
        Ok(())
    }

    /// Reads back and averages the zone queued by the last `copy_zone`, waiting for the GPU
    /// if it hasn't finished the copy yet.
    pub fn read(
        &mut self,
        context: &ID3D11DeviceContext,
        along_y: bool,
        stride: u32,
    ) -> Result<Vec<Rgb>> {
        let CopiedZone {
            width,
            height,
            order,
            spans,
        } = self.copied.take().context("no zone was copied")?;
        let staging = &self.staging.as_ref().context("no staging texture")?.texture;
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe {
            context
                .Map(staging, 0, D3D11_MAP_READ, 0, Some(&raw mut mapped))
                .context("mapping staging texture")?;
        }

        let pixels = Pixels {
            // The last row is not padded up to the full pitch.
            data: unsafe {
                std::slice::from_raw_parts(
                    mapped.pData.cast::<u8>(),
                    (mapped.RowPitch * (height - 1) + width * 4) as usize,
                )
            },
            width,
            height,
            row_pitch: mapped.RowPitch as usize,
            order,
        };
        let colors = average_segments(&pixels, along_y, &spans, stride);
        unsafe { context.Unmap(staging, 0) };
        Ok(colors)
    }
}

/// Reads a few thin lines across a frame (see `bars`), to find black bars.
///
/// The columns are copied side by side into one narrow texture and the rows on top of each
/// other into one low texture, so a reading takes two `Map`s.
#[derive(Default)]
pub struct StripSampler {
    columns: Option<Staging>,
    rows: Option<Staging>,
    /// Size of the frame the lines were copied from, until they are read.
    copied: Option<(u32, u32)>,
}

/// Brightness lines read from one frame.
pub struct Strips {
    /// Each as tall as the frame.
    pub columns: Vec<Vec<u8>>,
    /// Each as wide as the frame.
    pub rows: Vec<Vec<u8>>,
}

impl StripSampler {
    pub fn is_copied(&self) -> bool {
        self.copied.is_some()
    }

    /// Forgets a copy that wasn't read.
    pub fn discard(&mut self) {
        self.copied = None;
    }

    /// Queues the copy of the lines of `frame`.
    pub fn copy(
        &mut self,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        frame: &ID3D11Texture2D,
    ) -> Result<()> {
        self.copied = None;
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { frame.GetDesc(&raw mut desc) };
        channel_order(desc.Format)
            .with_context(|| format!("unsupported frame format {:?}", desc.Format))?;
        let (width, height) = (desc.Width, desc.Height);
        if width == 0 || height == 0 {
            return Ok(());
        }
        let count = LINES as u32;
        let columns = ensure_staging(&mut self.columns, device, count, height, desc.Format)?;
        let rows = ensure_staging(&mut self.rows, device, width, count, desc.Format)?;

        for i in 0..LINES {
            let x = line_position(i, width);
            let column = D3D11_BOX {
                left: x,
                top: 0,
                front: 0,
                right: x + 1,
                bottom: height,
                back: 1,
            };
            let y = line_position(i, height);
            let row = D3D11_BOX {
                left: 0,
                top: y,
                front: 0,
                right: width,
                bottom: y + 1,
                back: 1,
            };
            let (column, row) = (&raw const column, &raw const row);
            unsafe {
                context.CopySubresourceRegion(columns, 0, i as u32, 0, 0, frame, 0, Some(column));
                context.CopySubresourceRegion(rows, 0, 0, i as u32, 0, frame, 0, Some(row));
            }
        }
        self.copied = Some((width, height));
        Ok(())
    }

    /// Reads back the lines queued by the last `copy`.
    pub fn read(&mut self, context: &ID3D11DeviceContext) -> Result<Option<Strips>> {
        let Some((width, height)) = self.copied.take() else {
            return Ok(None);
        };
        let columns = &self.columns.as_ref().context("no staging texture")?.texture;
        let rows = &self.rows.as_ref().context("no staging texture")?.texture;
        let (width, height, count) = (width as usize, height as usize, LINES);

        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe {
            context
                .Map(columns, 0, D3D11_MAP_READ, 0, Some(&raw mut mapped))
                .context("mapping the staging texture of the columns")?;
        }
        let pitch = mapped.RowPitch as usize;
        // SAFETY: the texture is `count` pixels wide and `height` rows tall; the last row is
        // not padded up to the pitch.
        let data = unsafe {
            std::slice::from_raw_parts(mapped.pData.cast::<u8>(), pitch * (height - 1) + count * 4)
        };
        let column_lines = extract_columns(data, pitch, count, height);
        unsafe { context.Unmap(columns, 0) };

        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe {
            context
                .Map(rows, 0, D3D11_MAP_READ, 0, Some(&raw mut mapped))
                .context("mapping the staging texture of the rows")?;
        }
        let pitch = mapped.RowPitch as usize;
        // SAFETY: as above, `width` pixels wide and `count` rows tall.
        let data = unsafe {
            std::slice::from_raw_parts(mapped.pData.cast::<u8>(), pitch * (count - 1) + width * 4)
        };
        let row_lines = extract_rows(data, pitch, width, count);
        unsafe { context.Unmap(rows, 0) };

        Ok(Some(Strips {
            columns: column_lines,
            rows: row_lines,
        }))
    }
}

/// The channel order of a frame format, or `None` for a format the sampler can't read.
fn channel_order(format: DXGI_FORMAT) -> Option<ChannelOrder> {
    match format {
        DXGI_FORMAT_R8G8B8A8_UNORM | DXGI_FORMAT_R8G8B8A8_UNORM_SRGB => Some(ChannelOrder::Rgba),
        DXGI_FORMAT_B8G8R8A8_UNORM | DXGI_FORMAT_B8G8R8A8_UNORM_SRGB => Some(ChannelOrder::Bgra),
        _ => None,
    }
}
