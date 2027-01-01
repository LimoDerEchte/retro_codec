#!/usr/bin/env python3
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Plays a game in a libretro core without a window and records it losslessly.

record.py CORE GAME OUTPUT.mkv --input "60: 2*Start:5/60 600:Right+B" --skip 300

The input is a list of parts that are played one after the other, then no button is held:
  FRAMES:BUTTONS             hold the buttons (none if empty)
  TIMES*BUTTONS:HOLD/PAUSE   press the buttons several times
The picture is stored as the core delivers it, 15 and 16 bit colours expanded to 24 bit.
"""

import argparse
import ctypes as C
import math
import shutil
import subprocess
import sys
import tempfile
from fractions import Fraction
from pathlib import Path

import numpy as np

BUTTONS = ["B", "Y", "Select", "Start", "Up", "Down", "Left", "Right",
           "A", "X", "L", "R", "L2", "R2", "L3", "R3"]
JOYPAD = 1
JOYPAD_MASK = 256


class GameInfo(C.Structure):
    _fields_ = [("path", C.c_char_p), ("data", C.c_void_p), ("size", C.c_size_t), ("meta", C.c_char_p)]


class SystemInfo(C.Structure):
    _fields_ = [("name", C.c_char_p), ("version", C.c_char_p), ("extensions", C.c_char_p),
                ("need_fullpath", C.c_bool), ("block_extract", C.c_bool)]


class AvInfo(C.Structure):
    _fields_ = [("base_width", C.c_uint), ("base_height", C.c_uint), ("max_width", C.c_uint),
                ("max_height", C.c_uint), ("aspect", C.c_float), ("fps", C.c_double), ("rate", C.c_double)]


class Variable(C.Structure):
    _fields_ = [("key", C.c_char_p), ("value", C.c_char_p)]


class Core:
    def __init__(self, library, game, options, directory):
        self.buttons, self.frame, self.pixel_format = 0, None, 0
        self.empty = self.copied = True
        self.options = {k.encode(): v.encode() for k, v in options.items()}
        self.directory = C.c_char_p(str(directory).encode())
        self.lib = C.CDLL(str(Path(library).resolve()))
        callbacks = [
            ("environment", C.CFUNCTYPE(C.c_bool, C.c_uint, C.c_void_p), self._environment),
            ("video_refresh", C.CFUNCTYPE(None, C.c_void_p, C.c_uint, C.c_uint, C.c_size_t), self._video),
            ("audio_sample", C.CFUNCTYPE(None, C.c_int16, C.c_int16), lambda left, right: None),
            ("audio_sample_batch", C.CFUNCTYPE(C.c_size_t, C.c_void_p, C.c_size_t), lambda data, n: n),
            ("input_poll", C.CFUNCTYPE(None), lambda: None),
            ("input_state", C.CFUNCTYPE(C.c_int16, C.c_uint, C.c_uint, C.c_uint, C.c_uint), self._input),
        ]
        self.callbacks = []
        for name, kind, function in callbacks:
            callback = kind(function)
            self.callbacks.append(callback)
            getattr(self.lib, "retro_set_" + name)(callback)
        self.lib.retro_init()
        system = SystemInfo()
        self.lib.retro_get_system_info(C.byref(system))
        path = str(Path(game).resolve()).encode()
        if system.need_fullpath:
            info = GameInfo(path, None, 0, None)
        else:
            data = Path(game).read_bytes()
            self.data = C.create_string_buffer(data, len(data))
            info = GameInfo(path, C.cast(self.data, C.c_void_p), len(data), None)
        self.lib.retro_load_game.restype = C.c_bool
        if not self.lib.retro_load_game(C.byref(info)):
            sys.exit("the core rejects the game")
        self.av = AvInfo()
        self.lib.retro_get_system_av_info(C.byref(self.av))

    def _environment(self, command, data):
        command &= 0xFFFF
        if command == 3:  # can skip repeated frames
            C.cast(data, C.POINTER(C.c_bool))[0] = True
        elif command == 10:  # pixel format
            self.pixel_format = C.cast(data, C.POINTER(C.c_int))[0]
        elif command in (9, 31):  # directories for the BIOS and for saves
            C.cast(data, C.POINTER(C.c_char_p))[0] = self.directory
        elif command == 15:  # value of a core option
            variable = C.cast(data, C.POINTER(Variable))[0]
            if variable.key not in self.options:
                return False
            C.cast(data, C.POINTER(Variable))[0].value = self.options[variable.key]
        elif command == 17:  # options changed
            C.cast(data, C.POINTER(C.c_bool))[0] = False
        else:
            return False
        return True

    def _video(self, data, width, height, pitch):
        if data:
            self.frame = (C.string_at(data, pitch * height), width, height, pitch)

    def _input(self, port, device, index, button):
        if port or device != JOYPAD:
            return 0
        return self.buttons if button == JOYPAD_MASK else self.buttons >> button & 1

    def step(self, buttons):
        self.buttons = C.c_int16(buttons).value
        self.lib.retro_run()

    def picture(self):
        data, width, height, pitch = self.frame
        if self.pixel_format == 1:
            picture = np.frombuffer(data, np.uint8).reshape(height, pitch)[:, :width * 4] \
                .reshape(height, width, 4)[:, :, 2::-1]
            self.empty &= not (picture & 7).any()
            self.copied &= bool((picture & 7 == picture >> 5).all())
            return picture
        v = np.frombuffer(data, "<u2").reshape(height, pitch // 2)[:, :width].astype(np.uint32)
        if self.pixel_format == 2:
            r, g, b = v >> 11, v >> 5 & 63, v & 31
            # A core that draws 15 bit leaves the lowest bit of green empty or repeats the highest.
            self.empty &= not (g & 1).any()
            self.copied &= bool((g & 1 == g >> 5).all())
            green = g << 2 | g >> 4
        else:
            r, g, b = v >> 10 & 31, v >> 5 & 31, v & 31
            green = g << 3 | g >> 2
        return np.stack([r << 3 | r >> 2, green, b << 3 | b >> 2], -1).astype(np.uint8)


def mask(names):
    return sum(1 << BUTTONS.index(name) for name in names.split("+") if name)


def script(text):
    log = []
    for part in text.split():
        left, right = part.split(":")
        if "*" in left:
            times, names = left.split("*")
            hold, pause = map(int, right.split("/"))
            log += ([mask(names)] * hold + [0] * pause) * int(times)
        else:
            log += [mask(right)] * int(left)
    return log


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("core")
    p.add_argument("game")
    p.add_argument("output")
    p.add_argument("--input", default="", help="what is played, see above")
    p.add_argument("--skip", type=int, default=0, help="frames before the recording starts")
    p.add_argument("--frames", type=int, default=3600)
    p.add_argument("--bios", action="append", default=[], help="file the core needs, can be repeated")
    p.add_argument("--option", action="append", default=[], metavar="KEY=VALUE", help="core option, can be repeated")
    a = p.parse_args()
    if Path(a.output).exists():
        sys.exit(f"{a.output} exists already")

    log = script(a.input)
    with tempfile.TemporaryDirectory() as directory:
        for bios in a.bios:
            shutil.copy(bios, directory)
        core = Core(a.core, a.game, dict(o.split("=", 1) for o in a.option), directory)
        encoder, size, repeated, last = None, None, 0, None
        for i in range(a.skip + a.frames):
            core.step(log[i] if i < len(log) else 0)
            if i < a.skip:
                continue
            if core.frame is None:
                sys.exit("the core has not drawn a picture yet, use a larger --skip")
            picture = core.picture()
            if encoder is None:
                size = picture.shape
                rate = Fraction(core.av.fps).limit_denominator(100000)
                encoder = subprocess.Popen(
                    ["ffmpeg", "-v", "error", "-n", "-f", "rawvideo", "-pix_fmt", "rgb24",
                     "-s", f"{size[1]}x{size[0]}", "-r", str(rate), "-i", "-",
                     "-c:v", "libx264rgb", "-crf", "0", "-preset", "medium", a.output],
                    stdin=subprocess.PIPE)
            elif picture.shape != size:
                sys.exit(f"the picture size changed from {size} to {picture.shape} in frame {i}")
            raw = picture.tobytes()
            repeated += raw == last
            last = raw
            encoder.stdin.write(raw)
        encoder.stdin.close()
        if encoder.wait():
            sys.exit("ffmpeg failed")
    print(f"{a.output}: {size[1]}x{size[0]}, {a.frames} frames, {math.trunc(core.av.fps * 1000) / 1000} fps, "
          f"{repeated} repeated, {'pure RGB555' if core.empty or core.copied else 'more than 15 bit per pixel'}")


if __name__ == "__main__":
    main()
