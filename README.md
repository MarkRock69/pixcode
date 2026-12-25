# pixcode

A command-line tool that stores a file or string as RGB pixels in a PNG and decodes it back. Every three bytes form one pixel.

This is an encoding, not encryption or compression of the source data. Anyone with the image can recover the contents.

## Requirements

A current stable Rust toolchain. `xdg-open` is needed only for `--open`.

## Installation

Project layout:

    pixcode/
    ├── Cargo.toml
    ├── README.md
    └── src/
        └── main.rs

From the project directory:

    cargo install --path .

The binary is installed to `~/.cargo/bin`, which must be in `PATH`. To build without installing, run `cargo build --release`; the binary is `target/release/pixcode`.

## Encoding

    pixcode encode [OPTIONS] <FILE>
    pixcode encode [OPTIONS] --text <TEXT>

| Option | Description |
| --- | --- |
| `-t`, `--text <TEXT>` | Encode a string instead of a file |
| `-o`, `--output <PATH>` | Output image. Default: `<FILE>.png`, or `text.png` for strings |
| `-s`, `--scale <N>` | Draw each data pixel as an N×N block. Default: 1 |
| `-f`, `--force` | Overwrite an existing file |

Examples:

    pixcode encode report.pdf               # creates report.pdf.png
    pixcode encode report.pdf -o data.png
    pixcode encode -t "hello world"         # creates text.png
    pixcode encode report.pdf --scale 10    # 10x width and height

## Decoding

    pixcode decode [OPTIONS] <IMAGE>

| Option | Description |
| --- | --- |
| `-o`, `--output <PATH>` | Output file. `-` writes to stdout |
| `-f`, `--force` | Overwrite an existing file |
| `-s`, `--scale <N>` | Override the stored scale factor |
| `--open` | Open the decoded file with `xdg-open` |

Without `-o`, a file is restored under its stored name in the current directory. An image without a stored name, such as an encoded string, is written to stdout.

Examples:

    pixcode decode data.png                 # restores report.pdf
    pixcode decode data.png -o copy.pdf
    pixcode decode data.png -o - | sha256sum
    pixcode decode data.png --open

Use `--open` only with images from a trusted source.

## Image format

Output is an 8-bit RGB PNG. Bytes fill pixels left to right, top to bottom. Unused bytes at the end are zero.

Three `iTXt` metadata fields are stored:

| Key | Content |
| --- | --- |
| `pixcode:length` | Original size in bytes |
| `pixcode:scale` | Upscaling factor |
| `pixcode:name` | Original filename (files with UTF-8 names only) |

### Scaling

The scale factor is read from metadata when decoding. If metadata is stripped, pass the original factor with `--scale`. Every block must be a single colour. Images are limited to 1 GiB of raw pixel data.

### Dimensions

Images are square or landscape. The tool selects the smallest difference between width and height for which the padding does not exceed `floor(sqrt(pixels))`, then the least padding.

| Input | Pixels needed | Image size |
| --- | --- | --- |
| 11 bytes | 4 | 2×2 |
| 150 bytes | 50 | 8×7 |
| 180 bytes | 60 | 8×8 |

An empty input produces a 1×1 image.

## Limitations

- Only PNG input is decoded.
- JPEG conversion, smooth or non-integer resizing, filters and colour conversion corrupt the data. Transfer the image as a file, not as a photo, on messaging platforms.
- If metadata is stripped, all bytes are kept, including padding zeros, and a warning is printed. The filename is lost.
- 16-bit images and images with transparent pixels are rejected.
- The whole file is held in memory.
- The stored filename is readable by anyone with the image.

## Tests

    cargo test
