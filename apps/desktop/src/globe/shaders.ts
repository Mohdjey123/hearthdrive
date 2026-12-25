// The palette, as light: #CFDBD5 #E8EDDF #F5CB5C #242423 #333533.

export const EARTH_VERTEX = /* glsl */ `
varying vec2 vUv;
varying vec3 vNormal;
varying vec3 vPos;
void main() {
  vUv = uv;
  vNormal = normalize(position);
  vPos = position;
  gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.0);
}`

export const EARTH_FRAGMENT = /* glsl */ `
uniform sampler2D map;
uniform vec3 sun;
uniform vec4 lamps[12];
varying vec2 vUv;
varying vec3 vNormal;
varying vec3 vPos;

void main() {
  vec3 m = texture2D(map, vUv).rgb;
  // Distance to the coast, in texels of the large map; land is positive.
  float coast = (m.b - 0.502) * 48.0;
  float soft = clamp(fwidth(coast), 0.35, 6.0);
  float land = smoothstep(-soft, soft, coast);
  vec3 toEye = normalize(cameraPosition - vPos);
  float facing = max(dot(vNormal, toEye), 0.0);

  // Where the sun really is right now: a soft day, not a bright one.
  float day = smoothstep(-0.18, 0.45, dot(vNormal, sun));

  vec3 sea = mix(vec3(0.045, 0.047, 0.045), vec3(0.105, 0.113, 0.108), m.r * 1.5);
  vec3 ground = mix(vec3(0.115, 0.121, 0.116), vec3(0.43, 0.455, 0.44), pow(m.r, 1.05));
  vec3 color = mix(sea * mix(0.75, 1.35, day), ground * mix(0.72, 1.3, day), land);

  // Shores glow: a fine bright line with light falling inland from it.
  float line = exp(-coast * coast / (0.9 + soft * soft * 0.8));
  float inland = land * exp(-max(coast, 0.0) / 7.0);
  float shallows = (1.0 - land) * exp(min(coast, 0.0) / 7.0);
  color += vec3(0.91, 0.93, 0.87) * line * 0.3;
  color += vec3(0.38, 0.36, 0.27) * inland * 0.3;
  color += vec3(0.19, 0.18, 0.13) * shallows * 0.28;

  // City lights, by night.
  color += mix(vec3(0.961, 0.72, 0.27), vec3(1.0, 0.95, 0.8), m.g) * pow(m.g, 1.5) * mix(1.5, 0.25, day);

  // Devices light up the ground around them.
  for (int i = 0; i < 12; i++) {
    vec3 off = vNormal - lamps[i].xyz;
    float near = dot(off, off);
    color += vec3(0.6, 0.45, 0.16) * lamps[i].w * (exp(-near * 22.0) * 0.16 + exp(-near * 160.0) * 0.22) * (0.35 + land * 0.65);
  }

  // Light from above, and air along the edge.
  color *= mix(0.42, 1.08, smoothstep(-0.1, 0.95, facing));
  float rim = pow(1.0 - facing, 3.6);
  float high = smoothstep(-0.7, 0.8, vNormal.y);
  color += vec3(0.55, 0.47, 0.25) * rim * mix(0.4, 0.9, high);
  // A crisp line of light where the air is seen edge-on.
  color += vec3(1.0, 0.94, 0.76) * exp(-facing * facing * 260.0) * mix(0.15, 0.85, high);
  gl_FragColor = vec4(color, 1.0);
}`

export const AIR_VERTEX = /* glsl */ `
varying vec3 vNormal;
varying vec3 vPos;
void main() {
  vNormal = normalize(position);
  vPos = position * mat3(modelMatrix)[0][0];
  gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.0);
}`

/** The halo: brightest right at the edge of the Earth, gone at the edge of the shell. */
export const AIR_FRAGMENT = /* glsl */ `
varying vec3 vNormal;
varying vec3 vPos;
void main() {
  vec3 ray = normalize(vPos - cameraPosition);
  // How close this line of sight passes to the centre of the Earth.
  float pass = length(cross(cameraPosition, ray));
  float high = clamp((pass - 0.995) / 0.2, 0.0, 1.0);
  float glow = pow(1.0 - high, 4.5) * 0.5 + exp(-high * 42.0) * 0.6;
  float top = mix(0.35, 1.0, smoothstep(-0.8, 0.9, vNormal.y));
  gl_FragColor = vec4(vec3(0.8, 0.65, 0.3) * glow * top, 1.0);
}`

/** A band of constant width on the screen along an arc. */
export const ARC_VERTEX = /* glsl */ `
attribute vec3 before;
attribute vec3 after;
attribute float side;
attribute float along;
uniform vec2 screen;
uniform float width;
varying float vAlong;
varying float vSide;
void main() {
  vec4 here = projectionMatrix * modelViewMatrix * vec4(position, 1.0);
  vec4 a = projectionMatrix * modelViewMatrix * vec4(before, 1.0);
  vec4 b = projectionMatrix * modelViewMatrix * vec4(after, 1.0);
  vec2 way = (b.xy / b.w - a.xy / a.w) * screen;
  way = length(way) > 0.0001 ? normalize(way) : vec2(1.0, 0.0);
  here.xy += vec2(-way.y, way.x) * side * width / screen * here.w;
  vAlong = along;
  vSide = side;
  gl_Position = here;
}`

export const ARC_FRAGMENT = /* glsl */ `
uniform float grown;     // how much of the arc is there, 0 to 1
uniform float live;      // 1 connected, 0 not
uniform float sending;   // how busy, 0 to 1
uniform float receiving;
uniform vec2 moved;      // how far the sent and received light has come
uniform float beat;      // where the light of a check-in is, or below 0
uniform float marked;    // hovered or chosen
uniform float time;
uniform float beads;
varying float vAlong;
varying float vSide;

float comet(float at) {
  float x = fract(at);
  return pow(x, 9.0) * smoothstep(1.0, 0.985, x);
}

void main() {
  if (vAlong > grown) discard;
  float d = abs(vSide);
  float core = exp(-d * d * 90.0);
  float halo = exp(-d * d * 7.0) * (1.0 - d);
  float ends = smoothstep(0.0, 0.04, vAlong) * smoothstep(1.0, 0.96, vAlong) * 0.5 + 0.5;

  // Not connected: a faint broken line, no light in it.
  float dash = smoothstep(0.42, 0.5, abs(fract(vAlong * beads * 9.0) - 0.5) * 2.0);
  vec3 off = vec3(0.42, 0.44, 0.42) * core * dash * (0.34 + marked * 0.4);

  float breath = 0.86 + 0.14 * sin(time * 1.6 + vAlong * 4.0);
  vec3 sunny = vec3(0.961, 0.796, 0.361);
  vec3 on = mix(sunny, vec3(1.0, 0.96, 0.84), 0.35) * core * (0.72 + marked * 0.4) * breath;
  on += sunny * halo * (0.2 + marked * 0.16 + max(sending, receiving) * 0.2) * breath;

  // Real traffic: light runs the way the bytes go, more of it when more go.
  float light = comet(vAlong * beads - moved.x) * sending + comet((1.0 - vAlong) * beads - moved.y) * receiving;
  if (beat >= 0.0) {
    float x = vAlong - beat;
    light += (x < 0.0 ? exp(x * 16.0) : exp(-x * 90.0)) * 0.55;
  }
  on += vec3(1.0, 0.97, 0.88) * light * (core * 1.7 + halo * 0.6);

  // The tip shines while the arc is drawn.
  float tip = grown < 0.999 ? exp(-(grown - vAlong) * 30.0) : 0.0;
  on += vec3(1.0, 0.96, 0.84) * tip * (core + halo * 0.6);

  gl_FragColor = vec4(mix(off, on, live) * ends, 1.0);
}`

export const NODE_VERTEX = /* glsl */ `
uniform vec2 screen;
uniform float size;
varying vec2 vAt;
void main() {
  vec4 c = projectionMatrix * modelViewMatrix * vec4(0.0, 0.0, 0.0, 1.0);
  c.xy += position.xy * size / screen * c.w;
  vAt = position.xy;
  gl_Position = c;
}`

export const NODE_FRAGMENT = /* glsl */ `
uniform float live;
uniform float central;
uniform float busy;
uniform float marked;
uniform float time;
varying vec2 vAt;
void main() {
  float r = length(vAt);
  float dot_ = smoothstep(0.115, 0.085, r);
  float halo = exp(-r * r * 14.0) * smoothstep(1.0, 0.6, r);
  float ring = exp(-pow((r - 0.27 - marked * 0.05) * 38.0, 2.0));
  vec3 sunny = vec3(0.961, 0.796, 0.361);
  // Rings go out while data moves.
  float wave = fract(time * 0.7);
  float waves = busy * exp(-pow((r - 0.2 - wave * 0.7) * 26.0, 2.0)) * (1.0 - wave);
  // The main computer shines like a star.
  float flare = central * (exp(-abs(vAt.y) * 60.0) * exp(-abs(vAt.x) * 3.4) + 0.5 * exp(-abs(vAt.x) * 60.0) * exp(-abs(vAt.y) * 6.0)) * smoothstep(1.0, 0.5, r);
  vec3 on = vec3(1.0, 0.98, 0.9) * dot_ + sunny * (halo * (0.55 + central * 0.35 + marked * 0.3) + ring * (0.35 + central * 0.4 + marked * 0.5) + waves * 0.9)
    + vec3(1.0, 0.9, 0.62) * flare * (0.6 + 0.12 * sin(time * 1.3));
  vec3 off = vec3(0.5, 0.53, 0.5) * (smoothstep(0.1, 0.075, r) * 0.5 + ring * (0.4 + marked * 0.6));
  vec3 color = mix(off, on, live);
  gl_FragColor = vec4(color, 1.0);
}`
