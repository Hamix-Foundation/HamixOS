use crate::{Answer, Context, Data, Picture, Shown, decode};

const PLAIN: &str =
    "attribute vec2 place; varying vec2 at; void main() { at = place; gl_Position = vec4(place, 0.0, 1.0); }";
const TRIANGLES: f64 = 4.0;
const COLOR: f64 = 16384.0;
const FLOAT: f64 = 5126.0;
const SIDE: u32 = 16;

struct Screen {
    context: Context,
    program: f64,
}

fn number(answer: Answer) -> f64 {
    match answer {
        Answer::Number(value) => value,
        other => panic!("{other:?}"),
    }
}

fn reals(values: &[f32]) -> Data {
    Data::Bytes(values.iter().flat_map(|v| v.to_le_bytes()).collect())
}

impl Screen {
    fn new(vertex: &str, fragment: &str) -> Self {
        Self::sized(SIDE, vertex, fragment)
    }

    fn sized(side: u32, vertex: &str, fragment: &str) -> Self {
        let mut context = Context::new(side, side, false, false);
        let program = number(context.call("createProgram", &[], Data::Nothing));
        for (kind, source) in [(35633.0, vertex), (35632.0, fragment)] {
            let shader = number(context.call("createShader", &[kind], Data::Nothing));
            context.call("shaderSource", &[shader], Data::Text(source.into()));
            context.call("compileShader", &[shader], Data::Nothing);
            assert_eq!(
                context.call("shaderLog", &[shader], Data::Nothing),
                Answer::Text(String::new())
            );
            context.call("attachShader", &[program, shader], Data::Nothing);
        }
        context.call("linkProgram", &[program], Data::Nothing);
        assert_eq!(
            context.call("programLog", &[program], Data::Nothing),
            Answer::Text(String::new())
        );
        context.call("useProgram", &[program], Data::Nothing);
        Self { context, program }
    }

    fn full(fragment: &str) -> Self {
        let mut own = Self::new(PLAIN, &format!("precision mediump float; varying vec2 at; {fragment}"));
        own.fill(&[-1.0, -1.0, 3.0, -1.0, -1.0, 3.0]);
        own
    }

    fn fill(&mut self, places: &[f32]) {
        let buffer = number(self.context.call("createBuffer", &[], Data::Nothing));
        self.context.call("bindBuffer", &[34962.0, buffer], Data::Nothing);
        self.context.call("bufferData", &[34962.0], reals(places));
        self.context.call("enableVertexAttribArray", &[0.0], Data::Nothing);
        self.context
            .call("vertexAttribPointer", &[0.0, 2.0, FLOAT, 0.0, 0.0, 0.0], Data::Nothing);
    }

    fn set(&mut self, name: &str, values: &[f32]) {
        let place = number(
            self.context
                .call("getUniformLocation", &[self.program], Data::Text(name.into())),
        );
        self.context.call("uniform", &[place], Data::Reals(values.to_vec()));
    }

    fn draw(&mut self, count: f64) {
        self.context.call("drawArrays", &[TRIANGLES, 0.0, count], Data::Nothing);
        assert_eq!(self.context.call("getError", &[], Data::Nothing), Answer::Number(0.0));
    }

    fn picture(&mut self) -> Picture {
        match self.context.show(false) {
            Some(Shown::Picture(picture)) => picture,
            _ => panic!("nothing was drawn"),
        }
    }

    fn pixel(&mut self) -> u32 {
        self.draw(3.0);
        self.picture().pixels[0]
    }
}

#[test]
fn a_shader_fills_the_canvas() {
    let mut screen = Screen::full("uniform vec4 tint; void main() { gl_FragColor = tint; }");
    screen.set("tint", &[1.0, 0.0, 0.5, 1.0]);
    screen.draw(3.0);
    assert!(screen.picture().pixels.iter().all(|p| *p == 0xffff_0080));
}

#[test]
fn the_top_of_the_canvas_is_up() {
    let mut screen =
        Screen::full("void main() { gl_FragColor = vec4(step(0.0, at.y), step(8.0, gl_FragCoord.y), 0.0, 1.0); }");
    screen.draw(3.0);
    let pixels = screen.picture().pixels;
    assert_eq!((pixels[0], pixels[255]), (0xffff_ff00, 0xff00_0000));
}

#[test]
fn loops_functions_and_out_parameters_work() {
    let code = "void split(in float v, out float a, inout vec3 b) { a = v; b.zx += vec2(v); if (v > 0.1) return; b = vec3(9.0); }
        float sum() { float all = 0.0; for (int i = 0; i < 10; i++) { if (i == 2) continue; if (i == 5) break; all += float(i); } return all; }
        void main() { float a; vec3 b = vec3(0.0); split(0.2, a, b); float list[3]; list[1] = sum() / 8.0;
        gl_FragColor = vec4(a, b.x, list[1], 1.0); }";
    assert_eq!(Screen::full(code).pixel(), 0xff33_33ff);
}

#[test]
fn a_loop_without_an_end_is_stopped() {
    let mut screen = Screen::full("void main() { while (true) { } gl_FragColor = vec4(1.0); }");
    assert_eq!(screen.pixel(), 0);
}

#[test]
fn matrices_are_stored_by_columns() {
    let mut screen = Screen::full("uniform mat3 m; void main() { gl_FragColor = vec4(m * vec3(1.0, 0.0, 0.0), 1.0); }");
    screen.set("m", &[1.0, 0.0, 1.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0]);
    assert_eq!(screen.pixel(), 0xffff_00ff);
}

#[test]
fn depth_and_culling_choose_what_is_seen() {
    let vertex = "attribute vec3 place; void main() { gl_Position = vec4(place, 1.0); }";
    let mut screen = Screen::new(
        vertex,
        "precision highp float; void main() { gl_FragColor = vec4(gl_FragCoord.z, 0.0, 0.0, 1.0); }",
    );
    let buffer = number(screen.context.call("createBuffer", &[], Data::Nothing));
    screen.context.call("bindBuffer", &[34962.0, buffer], Data::Nothing);
    let near = [-1.0, -1.0, -1.0, 3.0, -1.0, -1.0, -1.0, 3.0, -1.0];
    let mut all = near.to_vec();
    all.extend(near.chunks(3).flat_map(|v| [v[0], v[1], 1.0]));
    screen.context.call("bufferData", &[34962.0], reals(&all));
    screen.context.call("enableVertexAttribArray", &[0.0], Data::Nothing);
    screen
        .context
        .call("vertexAttribPointer", &[0.0, 3.0, FLOAT, 0.0, 0.0, 0.0], Data::Nothing);
    screen.context.call("enable", &[2929.0], Data::Nothing);
    screen.draw(6.0);
    assert_eq!(screen.picture().pixels[0], 0xff00_0000);
    screen.context.call("enable", &[2884.0], Data::Nothing);
    screen.context.call("cullFace", &[1028.0], Data::Nothing);
    screen.context.call("clear", &[COLOR], Data::Nothing);
    screen.draw(6.0);
    assert_eq!(screen.picture().pixels[0], 0);
}

#[test]
fn edges_are_smooth_and_shared_edges_are_drawn_once() {
    let mut screen = Screen::full("void main() { gl_FragColor = vec4(0.25); }");
    screen.fill(&[-1.0, -1.0, 1.0, -1.0, 1.0, 1.0, -1.0, -1.0, 1.0, 1.0, -1.0, 1.0]);
    screen.context.call("enable", &[3042.0], Data::Nothing);
    screen.context.call("blendFunc", &[1.0, 1.0, 1.0, 1.0], Data::Nothing);
    screen.draw(6.0);
    assert!(screen.picture().pixels.iter().all(|p| *p == 0x4040_4040));
    screen.draw(3.0);
    let pixels = screen.picture().pixels;
    assert!(pixels.iter().any(|p| *p > 0 && *p < 0x4040_4040));
}

#[test]
fn strips_painted_side_by_side_leave_no_seams() {
    let mut screen = Screen::sized(515, PLAIN, "void main() { gl_FragColor = vec4(0.25); }");
    screen.fill(&[-1.0, -1.0, 1.0, -1.0, 1.0, 1.0, -1.0, -1.0, 1.0, 1.0, -1.0, 1.0]);
    screen.context.call("enable", &[3042.0], Data::Nothing);
    screen.context.call("blendFunc", &[1.0, 1.0, 1.0, 1.0], Data::Nothing);
    screen.draw(6.0);
    assert!(screen.picture().pixels.iter().all(|p| *p == 0x4040_4040));
}

#[test]
fn acts_survive_the_way_to_another_process() {
    let mut screen = Screen::full("uniform sampler2D t; void main() { gl_FragColor = texture2D(t, at); }");
    screen.draw(3.0);
    let Some(Shown::Acts(bytes)) = screen.context.show(true) else {
        panic!("nothing was sent");
    };
    let acts = decode(&bytes).expect("the acts are whole");
    assert_eq!(crate::encode(&acts), bytes);
    assert!((0..bytes.len()).all(|end| decode(&bytes[..end]).is_none()));
}

#[test]
fn wrong_shaders_and_calls_are_refused() {
    for source in [
        "void main() { gl_FragColor = 1; }",
        "void main() {",
        "#if\n",
        "void f(); void main() { f(); }",
        "(((((",
    ] {
        let mut context = Context::new(SIDE, SIDE, false, false);
        let program = number(context.call("createProgram", &[], Data::Nothing));
        for (kind, source) in [(35633.0, PLAIN), (35632.0, source)] {
            let shader = number(context.call("createShader", &[kind], Data::Nothing));
            context.call("shaderSource", &[shader], Data::Text(source.into()));
            context.call("compileShader", &[shader], Data::Nothing);
            context.call("attachShader", &[program, shader], Data::Nothing);
        }
        context.call("linkProgram", &[program], Data::Nothing);
        assert_eq!(
            context.call("programStatus", &[program], Data::Nothing),
            Answer::Flag(false),
            "{source}"
        );
    }
}

#[test]
fn every_side_of_a_cube_is_found() {
    const SIDES: [([f32; 3], u32); 6] = [
        ([1.0, 0.1, 0.2], 10),
        ([-1.0, 0.1, 0.2], 20),
        ([0.1, 1.0, 0.2], 30),
        ([0.1, -1.0, 0.2], 40),
        ([0.1, 0.2, 1.0], 50),
        ([0.1, 0.2, -1.0], 60),
    ];
    for ([x, y, z], shade) in SIDES {
        let source = format!(
            "uniform samplerCube t; void main() {{ gl_FragColor = textureCube(t, vec3({x:.1}, {y:.1}, {z:.1})); }}"
        );
        let mut screen = Screen::full(&source);
        let texture = number(screen.context.call("createTexture", &[], Data::Nothing));
        screen.context.call("bindTexture", &[34067.0, texture], Data::Nothing);
        for (i, (_, shade)) in SIDES.iter().enumerate() {
            let shade = *shade as u8;
            let place = [34069.0 + i as f64, 0.0, 6408.0, 5121.0, 1.0, 1.0, 0.0, 0.0, 0.0];
            let pixel = Data::Bytes(vec![shade, shade, shade, 255]);
            screen.context.call("texture", &place, pixel);
        }
        screen.draw(6.0);
        let wanted = 0xff00_0000 | shade << 16 | shade << 8 | shade;
        assert!(screen.picture().pixels.contains(&wanted), "{x} {y} {z}");
    }
}
