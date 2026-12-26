use super::Mode;
use crate::Soc;
use crate::map::DISPLAY_ENGINE;

const CONTROL: u32 = DISPLAY_ENGINE + 0x8000;
const RESETS: u32 = CONTROL;
const MIXER_CLOCKS: u32 = CONTROL + 0x04;
const BUS_CLOCKS: u32 = CONTROL + 0x08;
const CHANNEL_OWNERS: u32 = CONTROL + 0x24;
const FIRST_MIXER_PORTS: u32 = CONTROL + 0x28;
const FIRST_MIXER: u32 = 1 << 0;
const EVERYTHING_TO_THE_FIRST_MIXER: u32 = 0;
const PICTURE_CHANNEL: u32 = 6;
const PICTURE_CHANNEL_CODE: u32 = PICTURE_CHANNEL + 2;

const MIXER: u32 = CONTROL + 0x100;
const MIXER_ON: u32 = MIXER;
const MIXER_SIZE: u32 = MIXER + 0x08;
const MIXER_CLOCK: u32 = MIXER + 0x0c;
const MIXER_COMMIT: u32 = MIXER + 0x10;

const BLENDER: u32 = DISPLAY_ENGINE + 0x28_1000;
const PIPES: u32 = BLENDER;
const PIPE_FILL_COLOUR: u32 = BLENDER + 0x04;
const PIPE_SIZE: u32 = BLENDER + 0x08;
const PIPE_POSITION: u32 = BLENDER + 0x0c;
const ROUTES: u32 = BLENDER + 0x80;
const PREMULTIPLIED: u32 = BLENDER + 0x84;
const BACKGROUND: u32 = BLENDER + 0x88;
const BLENDER_SIZE: u32 = BLENDER + 0x8c;
const PIPE_BLENDING: u32 = BLENDER + 0x90;
const COLOUR_KEYS: u32 = BLENDER + 0xb0;
const OUTPUT_FORM: u32 = BLENDER + 0xfc;
const FIRST_PIPE_ON: u32 = 1 << 8;
const FIRST_PIPE_FILLED: u32 = 1 << 0;
const FIRST_PORT_TO_FIRST_PIPE: u32 = 0;
const SOURCE_OVER: u32 = 0x0301_0301;
const OPAQUE_BLACK: u32 = 0xff00_0000;

const LAYER: u32 = DISPLAY_ENGINE + 0x10_1000 + PICTURE_CHANNEL * 0x2_0000;
const LAYER_ATTRIBUTES: u32 = LAYER;
const LAYER_SIZE: u32 = LAYER + 0x04;
const LAYER_POSITION: u32 = LAYER + 0x08;
const LAYER_STRIDE: u32 = LAYER + 0x0c;
const LAYER_ADDRESS: u32 = LAYER + 0x10;
const LAYER_ADDRESS_HIGH: u32 = LAYER + 0x80;
const LAYER_WINDOW: u32 = LAYER + 0x88;
const LAYER_SCALER: u32 = LAYER + 0x3000;
const LAYER_ON: u32 = 1 << 0;
const LAYER_BLUE_FIRST: u32 = 4 << 8;
const LAYER_OPAQUE: u32 = 0xff << 24;

pub fn start(soc: &impl Soc, mode: &Mode, frame: u32) {
    let size = (mode.height() - 1) << 16 | (mode.width() - 1);
    for register in [RESETS, BUS_CLOCKS, MIXER_CLOCKS] {
        soc.change(register, 0, FIRST_MIXER);
    }
    for (register, value) in [
        (CHANNEL_OWNERS, EVERYTHING_TO_THE_FIRST_MIXER),
        (FIRST_MIXER_PORTS, PICTURE_CHANNEL_CODE),
        (MIXER_ON, 1),
        (MIXER_CLOCK, 1),
        (MIXER_SIZE, size),
        (BACKGROUND, OPAQUE_BLACK),
        (PIPE_FILL_COLOUR, OPAQUE_BLACK),
        (PIPE_SIZE, size),
        (PIPE_POSITION, 0),
        (ROUTES, FIRST_PORT_TO_FIRST_PIPE),
        (PREMULTIPLIED, 0),
        (BLENDER_SIZE, size),
        (PIPE_BLENDING, SOURCE_OVER),
        (COLOUR_KEYS, 0),
        (OUTPUT_FORM, 0),
        (PIPES, FIRST_PIPE_ON | FIRST_PIPE_FILLED),
        (LAYER_SIZE, size),
        (LAYER_POSITION, 0),
        (LAYER_STRIDE, mode.stride()),
        (LAYER_ADDRESS, frame),
        (LAYER_ADDRESS_HIGH, 0),
        (LAYER_WINDOW, size),
        (LAYER_SCALER, 0),
        (LAYER_ATTRIBUTES, LAYER_OPAQUE | LAYER_BLUE_FIRST | LAYER_ON),
        (MIXER_COMMIT, 1),
    ] {
        soc.write(register, value);
    }
}
