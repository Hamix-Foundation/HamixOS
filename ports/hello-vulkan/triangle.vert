#version 450

layout(push_constant) uniform Frame {
	float angle;
	float aspect;
} frame;

layout(location = 0) out vec3 color;

const vec2 corners[3] = vec2[](vec2(0.0, -0.7), vec2(0.62, 0.45), vec2(-0.62, 0.45));
const vec3 colors[3] = vec3[](vec3(0.96, 0.33, 0.26), vec3(0.27, 0.80, 0.45), vec3(0.25, 0.50, 0.97));

void main() {
	vec2 p = corners[gl_VertexIndex];
	float c = cos(frame.angle);
	float s = sin(frame.angle);
	vec2 turned = vec2(c * p.x - s * p.y, s * p.x + c * p.y);
	gl_Position = vec4(turned.x / frame.aspect, turned.y, 0.0, 1.0);
	color = colors[gl_VertexIndex];
}
