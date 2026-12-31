// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Tests of the built program with synthetic pictures.
//!
//! Tests that need ffmpeg are skipped with a message if it is missing. If the
//! variable RETRO_CODEC_REQUIRE_FFMPEG is set they fail instead.

use std::ffi::OsStr;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const PROGRAM: &str = env!("CARGO_BIN_EXE_retro-codec");
const W: usize = 48;
const H: usize = 40;
const RAW: [&str; 4] = ["--size", "48x40", "--fps", "60"];

/// An empty folder, removed after a test that passes.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn write(&self, name: &str, data: &[u8]) {
        fs::write(self.0.join(name), data).unwrap();
    }

    fn read(&self, name: &str) -> Vec<u8> {
        fs::read(self.0.join(name)).unwrap()
    }

    fn names(&self) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(&self.0)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    fn command(&self, program: &str) -> Command {
        let mut command = Command::new(program);
        command.current_dir(&self.0).stdin(Stdio::null());
        command
    }

    /// Runs the program. The arguments are separated by spaces.
    fn run(&self, line: &str) -> Run {
        self.args(line.split_whitespace())
    }

    fn args<S: AsRef<OsStr>>(&self, args: impl IntoIterator<Item = S>) -> Run {
        Run::new(self.command(PROGRAM).args(args).output().unwrap())
    }

    fn piped(&self, line: &str, input: &[u8]) -> Run {
        let mut child = self
            .command(PROGRAM)
            .args(line.split_whitespace())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        let input = input.to_vec();
        let feeder = std::thread::spawn(move || {
            let _ = stdin.write_all(&input);
        });
        let output = child.wait_with_output().unwrap();
        feeder.join().unwrap();
        Run::new(output)
    }

    fn ffmpeg(&self, line: &str) {
        let output = self
            .command("ffmpeg")
            .args(["-v", "error", "-y"])
            .args(line.split_whitespace())
            .output()
            .unwrap();
        let errors = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{line}\n{errors}");
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}

struct Run {
    code: i32,
    out: Vec<u8>,
    err: String,
}

impl Run {
    fn new(output: Output) -> Self {
        let err = String::from_utf8_lossy(&output.stderr).into_owned();
        assert!(!err.contains("panicked"), "{err}");
        Self {
            code: output.status.code().expect("ended by a signal"),
            out: output.stdout,
            err,
        }
    }

    #[track_caller]
    fn ok(self) -> Self {
        self.code(0)
    }

    #[track_caller]
    fn code(self, code: i32) -> Self {
        assert_eq!(self.code, code, "{}", self.err);
        self
    }

    #[track_caller]
    fn says(self, text: &str) -> Self {
        assert!(self.err.contains(text), "{:?} not in {}", text, self.err);
        self
    }
}

/// RGB555 pictures: a scrolling pattern with a moving block, some of them repeated.
fn pictures(frames: usize) -> Vec<u16> {
    let mut v = Vec::new();
    for t in 0..frames {
        let t = t - t % 3 / 2;
        for y in 0..H {
            for x in 0..W {
                let (a, b) = ((x + t) / 4, (y + t / 2) / 4);
                let mut c = (a * 2741 + b * 7919 + a * b) as u16 & 0x7fff;
                if (x + 40 - t % 40) % 40 < 8 && (10..18).contains(&y) {
                    c = 0x7fff - (y as u16 * 33);
                }
                v.push(c);
            }
        }
    }
    v
}

fn words(pixels: &[u16]) -> Vec<u8> {
    pixels.iter().flat_map(|p| p.to_le_bytes()).collect()
}

/// To RGB with 8 bits. `repeat` says how the lower bits are filled.
fn rgb24(pixels: &[u16], repeat: bool) -> Vec<u8> {
    let channel = |v: u16| {
        let v = v as u8 & 31;
        v << 3 | if repeat { v >> 2 } else { 0 }
    };
    pixels
        .iter()
        .flat_map(|&p| [channel(p >> 10), channel(p >> 5), channel(p)])
        .collect()
}

/// To RGB with the 6 bits for green of RGB565.
fn rgb24_from_565(pixels: &[u16]) -> Vec<u8> {
    let five = |v: u16| (v as u8 & 31) << 3 | (v as u8 & 31) >> 2;
    let six = |v: u16| (v as u8 & 63) << 2 | (v as u8 & 63) >> 4;
    pixels
        .iter()
        .flat_map(|&p| [five(p >> 11), six(p >> 5), five(p)])
        .collect()
}

fn with_alpha(rgb: &[u8], alpha: u8, bgr: bool) -> Vec<u8> {
    rgb.chunks_exact(3)
        .flat_map(|c| {
            if bgr {
                [c[2], c[1], c[0], alpha]
            } else {
                [c[0], c[1], c[2], alpha]
            }
        })
        .collect()
}

fn encode_line(layout: &str) -> String {
    format!("encode --raw {layout} {}", RAW.join(" "))
}

#[test]
fn raw_layouts_come_back_exactly() {
    let folder = Folder::new("layouts");
    let pixels = pictures(20);
    let zeros = rgb24(&pixels, false);
    let repeat = rgb24(&pixels, true);
    let high: Vec<u16> = pixels.iter().map(|p| p << 1 | p >> 9).collect();
    let cases = [
        ("rgb555le", words(&pixels), "rgb555"),
        ("rgb565le", words(&high), "rgb565"),
        ("rgb24", zeros.clone(), "rgb555"),
        ("rgb24", repeat.clone(), "rgb555"),
        ("rgb24", rgb24_from_565(&high), "rgb565"),
        ("rgba", with_alpha(&zeros, 255, false), "rgb555"),
        ("bgra", with_alpha(&repeat, 255, true), "rgb555"),
    ];
    for level in ["fast", "default", "max", "fast --3d", "max --3d"] {
        for (layout, data, stored) in &cases {
            folder.write("in", data);
            let encode = encode_line(layout);
            folder
                .run(&format!(
                    "{encode} -f --level {level} --keyframes 7 in a.rcv"
                ))
                .ok()
                .says(stored);
            folder
                .run(&format!("decode -f --raw {layout} a.rcv out"))
                .ok();
            assert!(folder.read("out") == *data, "{layout} {level}");
            folder
                .run(&format!("verify --raw {layout} a.rcv in"))
                .ok()
                .says("all 20 frames are identical");
        }
    }
    assert_eq!(folder.names(), ["a.rcv", "in", "out"]);
}

#[test]
fn pipes() {
    let folder = Folder::new("pipes");
    let data = words(&pictures(10));
    let encoded = folder
        .piped(&(encode_line("rgb555le") + " - -"), &data)
        .ok();
    let decoded = folder.piped("decode --raw rgb555le - -", &encoded.out).ok();
    assert!(decoded.out == data);
    let info = folder.piped("info -", &encoded.out).ok();
    assert!(
        String::from_utf8(info.out)
            .unwrap()
            .contains("Complete         yes")
    );
    folder.piped("verify -", &encoded.out).ok();
    folder.write("a.rcv", &encoded.out);
    folder.piped("verify --raw rgb555le a.rcv -", &data).ok();
    // A pipe cannot be read again, so RGB565 has to be chosen by hand.
    let rgb565 = rgb24_from_565(&[0x0020; W * H]);
    let encode = encode_line("rgb24");
    folder
        .piped(&format!("{encode} - -"), &rgb565)
        .code(1)
        .says("--format rgb565");
    folder
        .piped(&format!("{encode} --format rgb565 - -"), &rgb565)
        .ok();
}

#[test]
fn frames_do_not_wait_for_the_next_one() {
    let folder = Folder::new("live");
    let start = |line: &str| {
        folder
            .command(PROGRAM)
            .args(line.split_whitespace())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap()
    };
    let mut encoder = start(&(encode_line("rgb555le") + " - -"));
    let mut decoder = start("decode --raw rgb555le - -");
    let (mut source, mut packets) = (
        encoder.stdin.take().unwrap(),
        encoder.stdout.take().unwrap(),
    );
    let mut packets_in = decoder.stdin.take().unwrap();
    let mut screen = decoder.stdout.take().unwrap();
    let relay = std::thread::spawn(move || {
        let mut buffer = [0; 4096];
        while let Ok(n @ 1..) = packets.read(&mut buffer) {
            packets_in.write_all(&buffer[..n]).unwrap();
        }
    });
    for frame in words(&pictures(5)).chunks(W * H * 2) {
        source.write_all(frame).unwrap();
        source.flush().unwrap();
        let mut shown = vec![0; frame.len()];
        screen.read_exact(&mut shown).unwrap();
        assert!(shown == frame);
    }
    drop(source);
    relay.join().unwrap();
    assert!(encoder.wait().unwrap().success());
    assert!(decoder.wait().unwrap().success());
}

/// The first frame fits RGB555 and the second one only RGB565, but a pipe with a name
/// cannot be read again for that.
#[cfg(unix)]
#[test]
fn pipes_with_a_name() {
    let folder = Folder::new("named");
    let mut data = vec![0; W * H * 3];
    data.extend(rgb24_from_565(&[0x0020; W * H]));
    // More than the program reads ahead, so that a second start would get the rest.
    data.resize(W * H * 3 * 100, 0);
    let encode = encode_line("rgb24");
    folder
        .piped(&format!("{encode} /dev/stdin a.rcv"), &data)
        .code(1)
        .says("frame 1 cannot be stored exactly")
        .says("--format rgb565");
    folder
        .piped(&format!("{encode} --format rgb565 /dev/stdin a.rcv"), &data)
        .ok();
    folder.write("in", &data);
    folder.run("verify --raw rgb24 a.rcv in").ok();
    folder.run(&format!("{encode} -f in a.rcv")).ok();
    folder.run("verify --raw rgb24 a.rcv in").ok();
    folder
        .piped("encode /dev/stdin b.rcv", &data)
        .code(1)
        .says("is not a normal file");
    assert_eq!(folder.names(), ["a.rcv", "in"]);
}

#[test]
fn the_3d_mode_is_only_used_on_request() {
    let folder = Folder::new("3d");
    folder.write("in", &words(&pictures(8)));
    let encode = encode_line("rgb555le");
    folder.run(&format!("{encode} in normal.rcv")).ok();
    folder.run(&format!("{encode} --3d in 3d.rcv")).ok();
    for (name, mode) in [("normal.rcv", "no"), ("3d.rcv", "yes")] {
        let text = String::from_utf8(folder.run(&format!("info {name}")).ok().out).unwrap();
        assert!(
            text.contains(&format!("3D mode          {mode}\n")),
            "{text}"
        );
    }
}

#[test]
fn info_shows_the_content() {
    let folder = Folder::new("info");
    folder.write("in", &rgb24(&pictures(30), false));
    let encode = encode_line("rgb24").replace("--fps 60", "--fps 59.7275");
    folder
        .run(&format!("{encode} --keyframes 10 in a.rcv"))
        .ok();
    let text = String::from_utf8(folder.run("info a.rcv").ok().out).unwrap();
    let size = folder.read("a.rcv").len();
    for expected in [
        "Size             48x40\n",
        "Pixel format     rgb555\n",
        "Frame rate       23891/400 (59.7275)\n",
        "Frames           30\n",
        "Duration         0.502 s\n",
        "Keyframes        3\n",
        &format!("Bytes per frame  {:.1} on average", size as f64 / 30.0),
        "8 bit source     lower bits were zero\n",
        "Exact            yes\n",
    ] {
        assert!(text.contains(expected), "{expected:?} not in\n{text}");
    }
}

#[test]
fn colours_that_do_not_fit_are_refused() {
    let folder = Folder::new("loss");
    let mut data = rgb24(&pictures(4), true);
    // Frame 2 at x 5, y 3.
    let at = (2 * W * H + 3 * W + 5) * 3;
    data[at..at + 3].copy_from_slice(&[1, 2, 3]);
    folder.write("in", &data);
    let encode = encode_line("rgb24");
    folder
        .run(&format!("{encode} in a.rcv"))
        .code(1)
        .says("frame 2 cannot be stored exactly: the colour (1, 2, 3) at x 5, y 3");
    assert_eq!(folder.names(), ["in"]);
    folder
        .run(&format!("{encode} --allow-loss in a.rcv"))
        .ok()
        .says("1 of 4 frames are not stored exactly");
    let info = String::from_utf8(folder.run("info a.rcv").ok().out).unwrap();
    assert!(info.contains("no, reduced with --allow-loss from frame 2 on"));
    folder
        .run("verify --raw rgb24 a.rcv in")
        .code(1)
        .says("frame 2 differs at x 5, y 3: original (1, 2, 3), .rcv file (0, 0, 0)");
    folder.run("verify --raw rgb24 --allow-loss a.rcv in").ok();
    folder
        .run("decode --raw rgb24 a.rcv out")
        .ok()
        .says("from frame 2 on");
    data[at..at + 3].fill(0);
    assert!(folder.read("out") == data);
    // A real difference is also found in the reduced pictures.
    data[at] = 8;
    folder.write("in", &data);
    folder
        .run("verify --raw rgb24 --allow-loss a.rcv in")
        .code(1)
        .says("frame 2 differs at x 5, y 3");
}

#[test]
fn lower_bits_may_change_between_frames() {
    let folder = Folder::new("fill");
    let pixels = pictures(4);
    let (zeros, repeat) = (rgb24(&pixels, false), rgb24(&pixels, true));
    let half = zeros.len() / 2;
    let mut data = vec![0; W * H * 3];
    data.extend(&zeros[..half]);
    data.extend(&repeat[half..]);
    folder.write("in", &data);
    let encode = encode_line("rgb24");
    folder.run(&format!("{encode} in a.rcv")).ok();
    folder.run("decode --raw rgb24 a.rcv out").ok();
    assert!(folder.read("out") == data);
    // Both kinds in one frame cannot be stored.
    let mut mixed = zeros[..W * H * 3].to_vec();
    mixed[..3].copy_from_slice(&[8, 8, 255]);
    folder.write("in", &mixed);
    folder.run(&format!("{encode} in b.rcv")).code(1);
}

#[test]
fn transparency_and_unused_bits() {
    let folder = Folder::new("alpha");
    let rgb = rgb24(&pictures(2), false);
    folder.write("in", &with_alpha(&rgb, 0, true));
    let encode = encode_line("bgra");
    folder
        .run(&format!("{encode} in a.rcv"))
        .ok()
        .says("the fourth byte");
    folder
        .run("verify --raw bgra a.rcv in")
        .ok()
        .says("alpha channel");
    folder.run("decode --raw bgra a.rcv out").ok();
    assert!(folder.read("out") == with_alpha(&rgb, 255, true));

    let mut data = with_alpha(&rgb, 255, true);
    data[7] = 254;
    folder.write("in", &data);
    folder
        .run(&format!("{encode} in b.rcv"))
        .code(1)
        .says("partly transparent");
    folder.run(&format!("{encode} --allow-loss in b.rcv")).ok();
    folder.run("decode -f --raw bgra b.rcv out").ok();
    assert!(folder.read("out") == with_alpha(&rgb, 255, true));

    let mut data = words(&pictures(2));
    data[1] |= 0x80;
    folder.write("in", &data);
    let encode = encode_line("rgb555le");
    folder
        .run(&format!("{encode} in c.rcv"))
        .code(1)
        .says("highest bit");
    folder.run(&format!("{encode} --allow-loss in c.rcv")).ok();
    folder.run("verify --raw rgb555le c.rcv in").code(1);
}

#[test]
fn wrong_raw_input() {
    let folder = Folder::new("wrong");
    let encode = encode_line("rgb555le");
    folder.write("in", &words(&pictures(2))[..W * H * 4 - 1]);
    folder
        .run(&format!("{encode} in a.rcv"))
        .code(1)
        .says("ends inside frame 1, after 3839 of 3840 bytes");
    folder
        .run(&format!("{encode} --allow-loss in a.rcv"))
        .ok()
        .says("This part is dropped");
    folder.write("in", &[]);
    folder
        .run(&format!("{encode} in b.rcv"))
        .code(1)
        .says("no frames");
    folder
        .run(&format!("{encode} missing b.rcv"))
        .code(1)
        .says("cannot open \"missing\"");
    folder.run(&format!("{encode} . b.rcv")).code(1);
    folder.run(&format!("{encode} in no/folder/b.rcv")).code(1);
    assert_eq!(folder.names(), ["a.rcv", "in"]);
}

#[test]
fn verify_finds_missing_and_additional_frames() {
    let folder = Folder::new("counts");
    let data = words(&pictures(3));
    folder.write("in", &data);
    folder.run(&(encode_line("rgb555le") + " in a.rcv")).ok();
    folder.write("in", &data[..W * H * 4]);
    folder
        .run("verify --raw rgb555le a.rcv in")
        .code(1)
        .says("only 2 frames");
    folder.write("in", &words(&pictures(4)));
    folder
        .run("verify --raw rgb555le a.rcv in")
        .code(1)
        .says("more than 3 frames");
    folder
        .run("verify --raw rgb565le a.rcv in")
        .code(1)
        .says("the original has rgb565le pixels");
    folder
        .run("decode --raw rgb565le a.rcv out")
        .code(1)
        .says("the file has rgb555 pixels");
}

#[test]
fn existing_files_are_kept() {
    let folder = Folder::new("existing");
    folder.write("in", &words(&pictures(2)));
    folder.write("a.rcv", b"precious");
    let encode = encode_line("rgb555le");
    folder
        .run(&format!("{encode} in a.rcv"))
        .code(1)
        .says("exists already");
    assert_eq!(folder.read("a.rcv"), b"precious");
    folder
        .run(&format!("{encode} --force in in"))
        .code(1)
        .says("same file");
    folder.run(&format!("{encode} --force in a.rcv")).ok();
    folder.run("verify a.rcv").ok();
    // An error keeps the old file also with --force.
    let good = folder.read("a.rcv");
    folder.write("in", &[1]);
    folder.run(&format!("{encode} --force in a.rcv")).code(1);
    assert_eq!(folder.read("a.rcv"), good);
    assert_eq!(folder.names(), ["a.rcv", "in"]);
}

#[cfg(unix)]
#[test]
fn links_without_a_target() {
    let folder = Folder::new("links");
    folder.write("in", &words(&pictures(2)));
    std::os::unix::fs::symlink("nowhere", folder.0.join("a.rcv")).unwrap();
    let encode = encode_line("rgb555le");
    let run = folder.run(&format!("{encode} in a.rcv")).code(1);
    // It is refused before the work, not after it.
    assert!(!run.says("exists already").err.contains("frames"));
    folder.run(&format!("{encode} --force in a.rcv")).ok();
    folder.run("verify a.rcv").ok();
}

#[test]
fn odd_names() {
    let folder = Folder::new("names");
    let data = words(&pictures(2));
    let mut names = vec!["-x".to_string(), "--force".into(), "a b'é%d$(x)".into()];
    names.push("n".repeat(150));
    if cfg!(unix) {
        names.push("pipe:1".into());
        names.push("http://x".replace('/', "\\"));
        names.push("line\nbreak\"*?".into());
        names.push("n".repeat(255));
    }
    let encode = encode_line("rgb555le");
    for name in &names {
        folder.write("in", &data);
        let mut args: Vec<&str> = encode.split(' ').collect();
        args.extend(["--", "in", name]);
        folder.args(&args).ok();
        folder.args(["info", "--", name]).ok();
        folder
            .args(["decode", "--raw=rgb555le", "-f", "--", name, "in"])
            .ok();
        assert!(folder.read("in") == data);
    }
    assert_eq!(folder.names().len(), names.len() + 1);
}

#[test]
fn truncated_files_give_the_complete_frames() {
    let folder = Folder::new("truncated");
    let data = words(&pictures(6));
    folder.write("in", &data);
    folder.run(&(encode_line("rgb555le") + " in a.rcv")).ok();
    let full = folder.read("a.rcv");
    let mut last = 0;
    for cut in (0..full.len()).step_by(full.len() / 40) {
        folder.write("cut.rcv", &full[..cut]);
        let run = folder.run("decode -f --raw rgb555le cut.rcv out");
        if run.code == 1 {
            assert_eq!(last, 0, "{}", run.err);
            continue;
        }
        let run = run.code(3).says("the file is not complete");
        let out = folder.read("out");
        let frames = out.len() / (W * H * 2);
        assert!(out == data[..out.len()] && frames >= last);
        run.says(&format!("only the first {frames} frames"));
        last = frames;
        folder.run("info cut.rcv").code(3);
        folder.run("verify cut.rcv").code(3);
    }
    assert!(last >= 4);
}

#[test]
fn a_killed_program_leaves_a_usable_file() {
    let folder = Folder::new("killed");
    let data = words(&pictures(5));
    let mut child = folder
        .command(PROGRAM)
        .args((encode_line("rgb555le") + " - a.rcv").split(' '))
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(&data).unwrap();
    let start = std::time::Instant::now();
    loop {
        let names = folder.names();
        assert!(names.len() <= 1 && !names.contains(&"a.rcv".into()));
        if let [name] = &names[..] {
            let run = folder.run(&format!("decode -f --raw rgb555le {name} -"));
            if run.out == data {
                break;
            }
        }
        assert!(start.elapsed().as_secs() < 20);
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    child.kill().unwrap();
    child.wait().unwrap();
    assert_eq!(folder.names().len(), 1);
}

#[test]
fn damaged_files_are_never_accepted() {
    let folder = Folder::new("damaged");
    folder.write("in", &rgb24(&pictures(6), false));
    folder.run(&(encode_line("rgb24") + " in a.rcv")).ok();
    let good = folder.read("a.rcv");
    let step = good.len() * 8 / 400 + 1;
    for bit in (0..good.len() * 8).step_by(step) {
        let mut bad = good.clone();
        bad[bit / 8] ^= 1 << (bit % 8);
        folder.write("bad.rcv", &bad);
        let run = folder.run("verify bad.rcv");
        assert!([1, 3].contains(&run.code), "bit {bit}: {}", run.code);
        folder.run("decode -f --raw rgb24 bad.rcv out");
    }
    folder.write("bad.rcv", b"something else");
    folder
        .run("info bad.rcv")
        .code(1)
        .says("this is not an .rcv file");
}

#[test]
fn closed_pipes() {
    let folder = Folder::new("closed");
    folder.write("in", &words(&pictures(200)));
    folder.run(&(encode_line("rgb555le") + " in a.rcv")).ok();
    for line in ["decode --raw rgb555le a.rcv -", "help", "info a.rcv"] {
        let mut child = folder
            .command(PROGRAM)
            .args(line.split(' '))
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        drop(child.stdout.take());
        let output = child.wait_with_output().unwrap();
        let errors = String::from_utf8(output.stderr).unwrap();
        assert!(!errors.contains("panicked"), "{line}: {errors}");
        assert!(matches!(output.status.code(), Some(0 | 1)), "{line}");
    }
    // Also the messages may go nowhere.
    let mut child = folder
        .command(PROGRAM)
        .arg("nonsense")
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stderr.take());
    assert_eq!(child.wait().unwrap().code(), Some(2));
}

#[test]
fn usage_errors() {
    let folder = Folder::new("usage");
    folder.run("").code(2).says("Commands:");
    folder.run("encode a").code(2).says("OUTPUT is missing");
    folder
        .run("decode a.rcv b.avi")
        .code(2)
        .says(".mkv or .mp4");
    let help = folder.run("encode --help").ok();
    assert!(help.err.is_empty() && help.out.starts_with(b"Compresses"));
    let version = folder.run("--version").ok().out;
    let expected = format!("retro-codec {}\n", env!("CARGO_PKG_VERSION"));
    assert_eq!(String::from_utf8(version).unwrap(), expected);
}

#[test]
fn missing_ffmpeg_is_explained() {
    let folder = Folder::new("no_ffmpeg");
    folder.write("in", &words(&pictures(2)));
    folder.run(&(encode_line("rgb555le") + " in a.rcv")).ok();
    // On Windows the folder of the program and the system folders are searched too.
    for line in ["encode in b.rcv", "decode a.rcv b.mkv"] {
        let output = folder
            .command(PROGRAM)
            .args(line.split(' '))
            .env("PATH", &folder.0)
            .output()
            .unwrap();
        Run::new(output).code(1).says("Install ffmpeg");
    }
    assert_eq!(folder.names(), ["a.rcv", "in"]);
}

fn has_ffmpeg() -> bool {
    let works = |name| {
        Command::new(name)
            .arg("-version")
            .output()
            .is_ok_and(|o| o.status.success())
    };
    if works("ffmpeg") && works("ffprobe") {
        return true;
    }
    assert!(
        std::env::var_os("RETRO_CODEC_REQUIRE_FFMPEG").is_none_or(|v| v.is_empty()),
        "ffmpeg is missing"
    );
    eprintln!("skipped, ffmpeg and ffprobe are not installed");
    false
}

fn has_x264() -> bool {
    let output = Command::new("ffmpeg")
        .args(["-hide_banner", "-encoders"])
        .output()
        .unwrap();
    let found = String::from_utf8_lossy(&output.stdout).contains("libx264rgb");
    assert!(
        found || std::env::var_os("RETRO_CODEC_REQUIRE_FFMPEG").is_none_or(|v| v.is_empty()),
        "libx264rgb is missing"
    );
    if !found {
        eprintln!("skipped H.264, this ffmpeg has no libx264rgb");
    }
    found
}

const RAW_INPUT: &str = "-f rawvideo -pixel_format rgb24 -video_size 48x40 -framerate 60 -i in";

#[test]
fn video_files() {
    if !has_ffmpeg() {
        return;
    }
    let folder = Folder::new("video");
    let data = rgb24(&pictures(30), true);
    folder.write("in", &data);
    folder.ffmpeg(&format!("{RAW_INPUT} -c:v ffv1 -pix_fmt bgr0 -- -in.mkv"));
    folder
        .run("encode -- -in.mkv -a.rcv")
        .ok()
        .says("30 frames, 48x40, rgb555");
    folder
        .run("verify -- -a.rcv -in.mkv")
        .ok()
        .says("identical");
    folder.run("verify --raw rgb24 -- -a.rcv in").ok();
    let mut outputs = vec![("ffv1", "-b%d c.mkv"), ("ffv1", "d.mp4")];
    if has_x264() {
        outputs.extend([("h264", "-e.mkv"), ("h264", "f.mp4")]);
    }
    for (codec, name) in outputs {
        folder
            .args(["decode", "--codec", codec, "--", "-a.rcv", name])
            .ok();
        folder.args(["verify", "--", "-a.rcv", name]).ok();
        // Compares without this program.
        let mut output = folder
            .command("ffmpeg")
            .args(["-v", "error", "-i", &format!("file:{name}")])
            .args("-fps_mode passthrough -f rawvideo -pix_fmt rgb24 pipe:1".split(' '))
            .output()
            .unwrap();
        assert!(output.stdout == data, "{name}");
        // The time stamps are regular again.
        output = folder
            .command(PROGRAM)
            .args(["encode", "-f", "--", name, "g.rcv"])
            .output()
            .unwrap();
        Run::new(output).ok();
        let info = String::from_utf8(folder.run("info g.rcv").ok().out).unwrap();
        assert!(info.contains("Frame rate       60\n"), "{info}");
    }
}

#[test]
fn video_with_16_bit_pixels() {
    if !has_ffmpeg() {
        return;
    }
    let folder = Folder::new("video16");
    let data = words(&pictures(5));
    folder.write("in", &data);
    let input = RAW_INPUT.replace("rgb24", "rgb555le");
    folder.ffmpeg(&format!("{input} -c:v rawvideo -f nut in.nut"));
    folder.run("encode in.nut a.rcv").ok().says("rgb555");
    folder
        .run("encode --format rgb565 in.nut b.rcv")
        .code(1)
        .says("--format cannot differ");
    folder.run("decode --raw rgb555le a.rcv out").ok();
    assert!(folder.read("out") == data);
}

#[test]
fn variable_frame_rate_is_not_hidden() {
    if !has_ffmpeg() {
        return;
    }
    let folder = Folder::new("vfr");
    let pixels = pictures(20);
    folder.write("in", &rgb24(&pixels, true));
    let select = "-vf select='not(eq(n,3)+eq(n,4)+eq(n,8))' -fps_mode passthrough";
    folder.ffmpeg(&format!(
        "{RAW_INPUT} {select} -c:v ffv1 -pix_fmt bgr0 v.mkv"
    ));
    folder
        .run("encode v.mkv a.rcv")
        .code(1)
        .says("variable frame rate: frame 3");
    assert_eq!(folder.names(), ["in", "v.mkv"]);
    folder
        .run("encode --fps 60 v.mkv a.rcv")
        .ok()
        .says("17 frames");
    folder.run("decode --raw rgb555le a.rcv out").ok();
    let kept: Vec<u16> = pixels
        .chunks(W * H)
        .enumerate()
        .filter(|(n, _)| ![3, 4, 8].contains(n))
        .flat_map(|(_, frame)| frame)
        .copied()
        .collect();
    assert!(folder.read("out") == words(&kept));
}

#[test]
fn video_that_needs_a_conversion() {
    if !has_ffmpeg() {
        return;
    }
    let folder = Folder::new("yuv");
    folder.write("in", &rgb24(&pictures(5), true));
    folder.ffmpeg(&format!(
        "{RAW_INPUT} -f lavfi -i sine=d=0.1 -c:v ffv1 -pix_fmt yuv420p -c:a flac v.mkv"
    ));
    folder
        .run("encode v.mkv a.rcv")
        .code(1)
        .says("pixel format yuv420p");
    folder
        .run("encode --allow-loss v.mkv a.rcv")
        .ok()
        .says("has sound, which is not stored")
        .says("5 of 5 frames are not stored exactly");
    folder.run("verify a.rcv v.mkv").code(1);
    folder.run("verify --allow-loss a.rcv v.mkv").ok();
}

#[test]
fn video_problems() {
    if !has_ffmpeg() {
        return;
    }
    let folder = Folder::new("problems");
    folder.write("in", &rgb24(&pictures(10), true));
    folder
        .run("encode in a.rcv")
        .code(1)
        .says("ffprobe cannot read");
    folder.ffmpeg("-f lavfi -i sine=d=0.1 sound.wav");
    folder
        .run("encode sound.wav a.rcv")
        .code(1)
        .says("there is no video");
    folder.ffmpeg("-f lavfi -i testsrc=s=1040x16:d=0.1 -c:v ffv1 -pix_fmt bgr0 wide.mkv");
    folder
        .run("encode wide.mkv a.rcv")
        .code(1)
        .says("between 1 and 1024");
    // Two parts with different sizes.
    folder.ffmpeg(&format!("{RAW_INPUT} -c:v png -f image2pipe one"));
    folder.ffmpeg(&format!(
        "{RAW_INPUT} -vf crop=24:40 -c:v png -f image2pipe two"
    ));
    let mut both = folder.read("one");
    both.extend(folder.read("two"));
    folder.write("both.png", &both);
    folder.ffmpeg("-f image2pipe -c:v png -framerate 60 -i both.png -c copy both.mkv");
    folder
        .run("encode both.mkv a.rcv")
        .code(1)
        .says("the size of the pictures changes at frame 10");
    assert!(
        !folder
            .names()
            .iter()
            .any(|n| n.ends_with(".rcv") || n.ends_with(".part"))
    );
}
