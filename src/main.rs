use clap::{Parser, Subcommand};
use std::error::Error;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

const KEY_LEN: &str = "pixcode:length";
const KEY_NAME: &str = "pixcode:name";
const KEY_SCALE: &str = "pixcode:scale";

#[derive(Parser)]
#[command(about = "Store bytes as RGB pixels in a PNG")]
struct Cli {
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Encode a file or string
    Encode {
        #[arg(required_unless_present = "text", conflicts_with = "text")]
        file: Option<PathBuf>,
        #[arg(short, long)]
        text: Option<String>,
        /// Default: <file>.png or text.png
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Draw each data pixel as an N x N block
        #[arg(short, long, value_name = "N", default_value_t = 1,
              value_parser = clap::value_parser!(u32).range(1..))]
        scale: u32,
        #[arg(short, long)]
        force: bool,
    },
    /// Decode a PNG
    Decode {
        image: PathBuf,
        /// Output path, "-" for stdout. Default: stored name, else stdout
        #[arg(short, long)]
        output: Option<PathBuf>,
        #[arg(short, long)]
        force: bool,
        /// Override the stored scale factor
        #[arg(short, long, value_name = "N",
              value_parser = clap::value_parser!(u32).range(1..))]
        scale: Option<u32>,
        /// Open the result with xdg-open (trusted images only)
        #[arg(long)]
        open: bool,
    },
}

/// Near-square, landscape, padding pixels <= floor(sqrt(pixels)).
fn dimensions(pixels: u64) -> (u64, u64) {
    let n = pixels.max(1);
    let root = (n as f64).sqrt() as u64;
    (0..)
        .find_map(|d| {
            let mut h = root.saturating_sub(d / 2 + 1).max(1);
            while h * (h + d) < n {
                h += 1;
            }
            (h * (h + d) - n <= root).then_some((h + d, h))
        })
        .expect("n x 1 always fits")
}

/// Repeats each RGB pixel `scale` times in both directions.
fn upscale(data: &[u8], width: usize, scale: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() * scale * scale);
    for row in data.chunks_exact(width * 3) {
        let wide: Vec<u8> = row.chunks_exact(3).flat_map(|px| px.repeat(scale)).collect();
        for _ in 0..scale {
            out.extend_from_slice(&wide);
        }
    }
    out
}

/// Reverses `upscale`, rejecting blocks that are not a single colour.
fn downscale(data: &[u8], width: usize, scale: usize) -> Result<Vec<u8>> {
    let height = data.len() / (width * 3);
    if width % scale != 0 || height % scale != 0 {
        return Err("image size is not a multiple of the scale factor".into());
    }
    let small: Vec<u8> = data
        .chunks_exact(width * 3)
        .step_by(scale)
        .flat_map(|row| row.chunks_exact(3).step_by(scale).flatten().copied())
        .collect();
    if upscale(&small, width / scale, scale) != data {
        return Err("pixel blocks do not match the scale factor".into());
    }
    Ok(small)
}

fn create(path: &Path, force: bool) -> Result<File> {
    OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .create_new(!force)
        .open(path)
        .map_err(|e| format!("{}: {e} (--force overwrites)", path.display()).into())
}

fn encode(mut data: Vec<u8>, name: Option<String>, scale: u32, output: &Path, force: bool) -> Result<()> {
    let len = data.len();
    let (w, h) = dimensions(len.div_ceil(3) as u64);
    data.resize(usize::try_from(w * h * 3)?, 0);

    let too_large = "scaled image is too large";
    let out_w = u32::try_from(w)?.checked_mul(scale).ok_or(too_large)?;
    let out_h = u32::try_from(h)?.checked_mul(scale).ok_or(too_large)?;
    // Refuse anything over 1 GiB of raw pixels.
    if u64::from(out_w).saturating_mul(u64::from(out_h)) > (1 << 30) / 3 {
        return Err(too_large.into());
    }
    if scale > 1 {
        data = upscale(&data, w as usize, scale as usize);
    }

    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, out_w, out_h);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.add_itxt_chunk(KEY_LEN.into(), len.to_string())?;
    encoder.add_itxt_chunk(KEY_SCALE.into(), scale.to_string())?;
    if let Some(name) = name {
        encoder.add_itxt_chunk(KEY_NAME.into(), name)?;
    }
    let mut writer = encoder.write_header()?;
    writer.write_image_data(&data)?;
    writer.finish()?;

    create(output, force)?.write_all(&bytes)?;
    eprintln!("{}: {out_w}x{out_h}, {len} bytes", output.display());
    Ok(())
}

/// Returns the data and the stored filename.
fn decode(image: &Path, scale: Option<u32>) -> Result<(Vec<u8>, Option<String>)> {
    let mut decoder = png::Decoder::new(BufReader::new(File::open(image)?));
    decoder.set_transformations(png::Transformations::EXPAND);
    let mut reader = decoder.read_info()?;

    let (mut len, mut name, mut stored_scale) = (None, None, 1);
    for chunk in &reader.info().utf8_text {
        match chunk.keyword.as_str() {
            KEY_LEN => len = Some(chunk.get_text()?.parse::<usize>()?),
            KEY_NAME => name = Some(chunk.get_text()?),
            KEY_SCALE => stored_scale = chunk.get_text()?.parse::<u32>()?,
            _ => {}
        }
    }

    let mut buf = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf)?;
    buf.truncate(info.buffer_size());
    if info.bit_depth != png::BitDepth::Eight {
        return Err("16-bit images are not supported".into());
    }

    // Lossless optimisers may change the colour type; normalise to RGB.
    let channels = info.color_type.samples();
    let mut data = Vec::new();
    for px in buf.chunks_exact(channels) {
        if (channels == 2 || channels == 4) && px[channels - 1] != 255 {
            return Err("image contains transparency".into());
        }
        if channels < 3 {
            data.extend([px[0]; 3]);
        } else {
            data.extend_from_slice(&px[..3]);
        }
    }

    let scale = scale.unwrap_or(stored_scale);
    if scale == 0 {
        return Err("invalid scale factor".into());
    }
    if scale > 1 {
        data = downscale(&data, info.width as usize, scale as usize)?;
    }

    match len {
        Some(len) if len <= data.len() => data.truncate(len),
        Some(_) => return Err("image is smaller than the stored length".into()),
        None => eprintln!("warning: no length metadata; keeping all bytes"),
    }
    Ok((data, name))
}

fn run() -> Result<()> {
    match Cli::parse().command {
        Cmd::Encode { file, text, output, scale, force } => {
            let (data, name, default) = match (file, text) {
                (Some(path), _) => {
                    let name = path.file_name().and_then(|n| n.to_str()).map(String::from);
                    let mut default = path.clone().into_os_string();
                    default.push(".png");
                    (fs::read(&path)?, name, PathBuf::from(default))
                }
                (None, Some(text)) => (text.into_bytes(), None, "text.png".into()),
                (None, None) => return Err("no input".into()),
            };
            encode(data, name, scale, &output.unwrap_or(default), force)
        }
        Cmd::Decode { image, output, force, scale, open } => {
            let (data, name) = decode(&image, scale)?;
            // Only the final path component of a stored name is trusted.
            let target = output
                .or_else(|| name.and_then(|n| Path::new(&n).file_name().map(PathBuf::from)))
                .filter(|p| p.as_os_str() != "-");
            match target {
                Some(path) => {
                    create(&path, force)?.write_all(&data)?;
                    eprintln!("wrote {}", path.display());
                    if open {
                        let status = Command::new("xdg-open").arg(fs::canonicalize(&path)?).status()?;
                        if !status.success() {
                            return Err("xdg-open failed".into());
                        }
                    }
                }
                None if open => return Err("--open requires a file; use -o".into()),
                None => io::stdout().write_all(&data)?,
            }
            Ok(())
        }
    }
}

fn main() {
    if let Err(e) = run() {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes() {
        assert_eq!(dimensions(0), (1, 1));
        assert_eq!(dimensions(60), (8, 8));
        assert_eq!(dimensions(50), (8, 7));
    }

    #[test]
    fn round_trip() {
        let path = std::env::temp_dir().join(format!("pixcode-{}.png", std::process::id()));
        for data in [vec![], vec![0], vec![1, 2, 3, 0, 0], (0..=255).collect()] {
            for scale in [1, 2, 7] {
                encode(data.clone(), Some("a.bin".into()), scale, &path, true).unwrap();
                let expected = (data.clone(), Some("a.bin".into()));
                assert_eq!(decode(&path, None).unwrap(), expected);
            }
        }
        fs::remove_file(path).unwrap();
    }
}
