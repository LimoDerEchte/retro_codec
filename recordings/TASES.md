# Recordings

One minute of each game, played by a tool-assisted speedrun (TAS) from [TASVideos](https://tasvideos.org).
The files are lossless: H.264 in lossless RGB mode for the picture and FLAC for the sound, in the native resolution of the console.

| Recording | Console | TAS | Author | Game version | Size | Frames | Frame rate | Audio | First movie frame |
|---|---|---|---|---|---|---|---|---|---|
| `super-mario-land.mkv` | Game Boy | [hard mode, 6596M](https://tasvideos.org/6596M) | MUGG | World, V1.0 | 160x144 | 3584 | 59.73 | 32768 Hz | 20 |
| `super-mario-land-2.mkv` | Game Boy | [4042M](https://tasvideos.org/4042M) | dadinfinitum | USA/Europe, V1.0 | 160x144 | 3584 | 59.73 | 32768 Hz | 690 |
| `links-awakening-dx.mkv` | Game Boy Color | [4017M](https://tasvideos.org/4017M) | TwistedTammer | USA/Europe, V1.0 | 160x144 | 3584 | 59.73 | 32768 Hz | 1010 |
| `the-minish-cap.mkv` | Game Boy Advance | [6214M](https://tasvideos.org/6214M) | Tompa | Japan | 240x160 | 3584 | 59.73 | 44100 Hz | about 9684 |
| `super-mario-bros.mkv` | NES | [warpless, 3728M](https://tasvideos.org/3728M) | HappyLee, Mars608 | World | 256x240 | 3606 | 60.10 | 48000 Hz | 38 |
| `super-mario-bros-2.mkv` | NES | [warpless, 6366M](https://tasvideos.org/6366M) | Aglar, andrewg, Alyosha | USA, PRG0 | 256x240 | 3606 | 60.10 | 48000 Hz | 150 |
| `super-mario-bros-3.mkv` | NES | [warpless, 3028M](https://tasvideos.org/3028M) | Lord_Tom, Tompa | USA, PRG0 | 256x240 | 3606 | 60.10 | 48000 Hz | 130 |
| `a-link-to-the-past.mkv` | SNES | [full inventory, 3874M](https://tasvideos.org/3874M) | fmp, Yuzuhara_3 | Japan, V1.0 | 256x224 | 3606 | 60.10 | 32040 Hz | 1110 |

## How they were made

The TAS inputs were played back in libretro cores: gambatte (Game Boy), mGBA (Game Boy Advance), fceumm (NES) and snes9x (SNES).
The Game Boy and Game Boy Advance movies were made in other emulators with slightly different loading times, so a few empty frames were added or skipped while the screen was loading.
Super Mario Land was switched to hard mode at the title screen, because the TAS starts there.
In Link's Awakening DX, one random seed was set when leaving the first house.

The games belong to Nintendo, the TASes to their authors. The recordings are not covered by the licence of this crate and are not part of the published package.
