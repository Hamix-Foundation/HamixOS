use hxweb_gl::{Context, Data, Picture, Shown, decode};

use crate::painter::Painter;
use crate::stage::Stage;

const SIDE: u32 = 96;
const NEAR: i32 = 3;
const FEW: usize = 200;
const VERTEX: &str = "attribute vec3 place; attribute vec3 tint; uniform mat3 turn; varying vec3 color;
    void main() { color = tint; vec3 at = turn * place; gl_Position = vec4(at.xy, at.z * 0.5, 1.0 + at.z * 0.3); }";
const FRAGMENT: &str = "precision mediump float; varying vec3 color; uniform sampler2D mask;
    vec3 bend(in vec3 v, inout float k) { for (int i = 0; i < 3; i++) { k += 0.1; if (i == 1) continue; v.xy = v.yx; } return v; }
    void main() { float k = 0.0; vec3 c = bend(color, k); c.z *= smoothstep(0.0, 40.0, gl_FragCoord.y);
    gl_FragColor = vec4(mix(c, texture2D(mask, color.xy).rgb, k), 1.0); }";

fn call(context: &mut Context, op: &str, numbers: &[f64]) -> f64 {
    match context.call(op, numbers, Data::Nothing) {
        hxweb_gl::Answer::Number(value) => value,
        _ => 0.0,
    }
}

fn text(context: &mut Context, op: &str, id: f64, value: &str) -> f64 {
    match context.call(op, &[id], Data::Text(value.into())) {
        hxweb_gl::Answer::Number(value) => value,
        _ => 0.0,
    }
}

fn scene() -> Context {
    let mut gl = Context::new(SIDE, SIDE, false, false);
    let program = call(&mut gl, "createProgram", &[]);
    for (kind, source) in [(35633.0, VERTEX), (35632.0, FRAGMENT)] {
        let shader = call(&mut gl, "createShader", &[kind]);
        text(&mut gl, "shaderSource", shader, source);
        call(&mut gl, "compileShader", &[shader]);
        call(&mut gl, "attachShader", &[program, shader]);
    }
    call(&mut gl, "linkProgram", &[program]);
    call(&mut gl, "useProgram", &[program]);
    let corners: [[f32; 6]; 6] = [
        [-0.8, -0.8, 0.0, 1.0, 0.0, 0.0],
        [0.8, -0.7, 0.5, 0.0, 1.0, 0.0],
        [0.0, 0.8, -0.5, 0.0, 0.0, 1.0],
        [-0.6, 0.6, 0.4, 1.0, 1.0, 0.0],
        [-0.5, -0.9, -0.4, 0.0, 1.0, 1.0],
        [0.9, 0.3, 0.1, 1.0, 0.0, 1.0],
    ];
    let bytes = corners.iter().flatten().flat_map(|v| v.to_le_bytes()).collect();
    let buffer = call(&mut gl, "createBuffer", &[]);
    call(&mut gl, "bindBuffer", &[34962.0, buffer]);
    gl.call("bufferData", &[34962.0], Data::Bytes(bytes));
    for (name, offset) in [("place", 0.0), ("tint", 12.0)] {
        let at = text(&mut gl, "getAttribLocation", program, name);
        call(&mut gl, "enableVertexAttribArray", &[at]);
        call(&mut gl, "vertexAttribPointer", &[at, 3.0, 5126.0, 0.0, 24.0, offset]);
    }
    let texture = call(&mut gl, "createTexture", &[]);
    call(&mut gl, "bindTexture", &[3553.0, texture]);
    call(&mut gl, "texParameteri", &[3553.0, 10241.0, 9729.0]);
    let pixels = [[255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255], [255; 4]].concat();
    gl.call(
        "texture",
        &[3553.0, 0.0, 6408.0, 5121.0, 2.0, 2.0, 0.0, 0.0, 0.0],
        Data::Bytes(pixels),
    );
    let turn = text(&mut gl, "getUniformLocation", program, "turn");
    let (s, c) = 0.3f32.sin_cos();
    gl.call(
        "uniform",
        &[turn],
        Data::Reals(vec![c, s, 0.0, -s, c, 0.0, 0.0, 0.0, 1.0]),
    );
    call(&mut gl, "clearColor", &[0.1, 0.2, 0.3, 0.5]);
    call(&mut gl, "clear", &[16640.0]);
    call(&mut gl, "enable", &[2929.0]);
    call(&mut gl, "drawArrays", &[4.0, 0.0, 6.0]);
    call(&mut gl, "enable", &[3089.0]);
    call(&mut gl, "scissor", &[5.0, 7.0, 20.0, 10.0]);
    call(&mut gl, "clear", &[16384.0]);
    gl
}

fn is_near(a: u32, b: u32) -> bool {
    a.to_le_bytes()
        .iter()
        .zip(b.to_le_bytes())
        .all(|(a, b)| (i32::from(*a) - i32::from(b)).abs() <= NEAR)
}

fn is_inside(at: usize, picture: &Picture) -> bool {
    let (x, y) = (at as i32 % SIDE as i32, at as i32 / SIDE as i32);
    let edge = SIDE as i32;
    let own = picture.pixels[at];
    [(-1, 0), (1, 0), (0, -1), (0, 1)].iter().all(|(dx, dy)| {
        let (x, y) = (x + dx, y + dy);
        let is_out = x < 0 || y < 0 || x >= edge || y >= edge;
        is_out || is_near(own & 0xf0f0_f0f0, picture.pixels[(y * edge + x) as usize] & 0xf0f0_f0f0) || {
            let other = picture.pixels[(y * edge + x) as usize].to_le_bytes();
            own.to_le_bytes().iter().zip(other).all(|(a, b)| a.abs_diff(b) < 24)
        }
    })
}

#[test]
fn the_gpu_and_the_processor_draw_the_same() {
    let Some(painter) = Painter::new() else {
        eprintln!("there is no GPU here");
        return;
    };
    let Some(Shown::Acts(acts)) = scene().show(true) else {
        panic!("nothing was sent");
    };
    let Some(Shown::Picture(soft)) = scene().show(false) else {
        panic!("nothing was drawn");
    };
    let mut stage = Stage::default();
    stage.run(&painter, decode(&acts).expect("the acts are whole"));
    let hard = stage
        .picture(&painter)
        .expect("the picture is read")
        .expect("there is a picture");
    let pairs = soft.pixels.iter().zip(&hard.pixels).enumerate();
    let different = pairs
        .filter(|(i, (a, b))| is_inside(*i, &soft) && !is_near(**a, **b))
        .count();
    assert!(different < FEW / 4, "{different} pixels differ");
    let plain = soft.pixels[0];
    assert!(soft.pixels.iter().filter(|p| **p != plain).count() > FEW);
}
