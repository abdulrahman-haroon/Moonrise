import { OrbState } from '../bridge';

interface Look {
  a: number[];
  b: number[];
  p: number[];
}

const hex = (colour: string) => [1, 3, 5].map((i) => parseInt(colour.slice(i, i + 2), 16) / 255);
const look = (a: string, b: string, p: number[]): Look => ({ a: hex(a), b: hex(b), p });

const LOOKS: Record<OrbState, Look> = {
  idle: look('#2563eb', '#60a5fa', [0.08, 0.15, 1, 0]),
  listening: look('#0a6cff', '#00b3ff', [0.45, 1.8, 1, 0]),
  thinking: look('#1d4ed8', '#7c3aed', [0.55, 3.6, 1, 0]),
  replying: look('#0369a1', '#2563eb', [0.15, 0.6, 1, 0]),
  confirm: look('#c2640a', '#f59e0b', [0, 0.12, 1, 0]),
  executing: look('#1d4ed8', '#0ea5e9', [0.12, 2.4, 1, 0]),
  done: look('#0f8a7a', '#2563eb', [0, 0.3, 1, 0]),
  stopped: look('#a8324a', '#e58a99', [0, 0, 1, 0]),
  error: look('#c81e2b', '#f87171', [1.3, 2.2, 1, 0]),
  muted: look('#5b6b86', '#8b99b1', [0, 0, 0, 0]),
};

const VERTEX = 'attribute vec2 p;void main(){gl_Position=vec4(p,0.,1.);}';
const FRAGMENT = `precision highp float;
uniform vec2 uRes;uniform float uTime,uPhase,uLevel;uniform vec4 uP;uniform vec3 uA,uB;
float hash(vec2 p){return fract(sin(dot(p,vec2(127.1,311.7)))*43758.5453);}
float noise(vec2 p){vec2 i=floor(p),f=fract(p);f=f*f*(3.-2.*f);return mix(mix(hash(i),hash(i+vec2(1,0)),f.x),mix(hash(i+vec2(0,1)),hash(i+vec2(1,1)),f.x),f.y);}
void main(){
  vec2 p=(gl_FragCoord.xy*2.-uRes)/uRes.y;
  float r=length(p);
  vec3 col=mix(vec3(1.),vec3(.88,.93,1.),smoothstep(-.5,.6,dot(p,vec2(.55,-.85))));
  col=mix(col,uA,(.05+uLevel*.12)*smoothstep(.55,.1,r));
  for(int i=0;i<130;i++){
    float f=float(i);
    float h=hash(vec2(f,1.7)),k=hash(vec2(f,9.2));
    float y=1.-2.*(f+.5)/130.;
    float ring=sqrt(1.-y*y);
    float th=f*2.39996+uPhase*(.5+h*.7);
    vec3 s=vec3(cos(th)*ring,y,sin(th)*ring);
    s.yz=mat2(.92,.39,-.39,.92)*s.yz;
    float wob=noise(vec2(f*.37,uTime*1.6))-.5;
    float rad=.39*(1.+wob*uP.x+uLevel*(.14+.16*k));
    vec2 q=s.xy*rad;
    q=mix(q,vec2(s.x*.42,wob*.015),1.-uP.z);
    float size=(.014+.012*k)*(1.+s.z*.4);
    float a=smoothstep(size*1.5,size*.4,length(p-q))*(.62+.38*s.z);
    col=mix(col,mix(uA,uB,k*k),a);
  }
  col=mix(col,uA,smoothstep(.014,0.,abs(r-.545))*.55);
  float disc=smoothstep(.565,.545,r);
  float glow=exp(-max(r-.55,0.)*(9.-uLevel*4.))*(.3+uLevel*.45)*smoothstep(1.,.62,r);
  float alpha=max(disc,glow);
  gl_FragColor=vec4(mix(uA,col,disc)*alpha,alpha);
}`;

const SETTLE_SECONDS = 1.5;

export class OrbRenderer {
  private readonly draw: (time: number, phase: number, level: number) => void;
  private readonly now: Look = structuredClone(LOOKS.idle);
  private still = false;
  private state: OrbState = 'idle';
  private heard = 0;
  private level = 0;
  private time = 0;
  private phase = 0;
  private since = 0;
  private last = 0;
  private frame = 0;

  constructor(canvas: HTMLCanvasElement) {
    this.draw = this.prepare(canvas);
    this.wake();
  }

  show(state: OrbState): void {
    if (state === this.state) return;
    this.state = state;
    this.since = this.time;
    this.wake();
  }

  calm(still: boolean): void {
    this.still = still;
    this.wake();
  }

  hear(level: number): void {
    this.heard = level;
  }

  destroy(): void {
    cancelAnimationFrame(this.frame);
  }

  private wake(): void {
    cancelAnimationFrame(this.frame);
    this.last = performance.now();
    this.frame = requestAnimationFrame((t) => this.step(t));
  }

  private step(t: number): void {
    const dt = Math.min(Math.max(t - this.last, 0) / 1000, 0.05);
    this.last = t;
    const still = this.still;
    const target = LOOKS[this.state];
    const blend = still ? 1 : 1 - Math.exp(-dt * 6);
    for (const key of ['a', 'b', 'p'] as const) {
      target[key].forEach((v, i) => (this.now[key][i] += (v - this.now[key][i]) * blend));
    }
    this.time += dt;
    this.phase += dt * this.now.p[1];
    const breath = 0.22 + 0.14 * Math.sin(this.time * 6);
    const listening = this.state === 'listening';
    const input = listening ? Math.max(this.heard, still ? 0 : breath) : 0;
    this.level += (input - this.level) * Math.min(1, dt * 18);
    this.draw(still ? 2 : this.time, still ? 2 : this.phase, this.level);
    const resting = this.state === 'idle' || this.state === 'muted';
    if (still ? listening : !(resting && this.time - this.since > SETTLE_SECONDS)) {
      this.frame = requestAnimationFrame((next) => this.step(next));
    }
  }

  private prepare(canvas: HTMLCanvasElement) {
    const gl = canvas.getContext('webgl', { premultipliedAlpha: true });
    const program = gl?.createProgram();
    if (!gl || !program) return () => undefined;
    for (const [type, source] of [
      [gl.VERTEX_SHADER, VERTEX],
      [gl.FRAGMENT_SHADER, FRAGMENT],
    ] as const) {
      const shader = gl.createShader(type);
      if (!shader) continue;
      gl.shaderSource(shader, source);
      gl.compileShader(shader);
      gl.attachShader(program, shader);
    }
    gl.linkProgram(program);
    gl.useProgram(program);
    gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer());
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 3, -1, -1, 3]), gl.STATIC_DRAW);
    gl.enableVertexAttribArray(0);
    gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);
    canvas.width = canvas.height = 220 * Math.min(devicePixelRatio, 2);
    gl.viewport(0, 0, canvas.width, canvas.height);
    const at = (name: string) => gl.getUniformLocation(program, name);
    const [res, uTime, uPhase, uLevel, uP, uA, uB] = [
      'uRes',
      'uTime',
      'uPhase',
      'uLevel',
      'uP',
      'uA',
      'uB',
    ].map(at);
    return (time: number, phase: number, level: number) => {
      gl.uniform2f(res, canvas.width, canvas.height);
      gl.uniform1f(uTime, time);
      gl.uniform1f(uPhase, phase);
      gl.uniform1f(uLevel, level);
      gl.uniform4fv(uP, this.now.p);
      gl.uniform3fv(uA, this.now.a);
      gl.uniform3fv(uB, this.now.b);
      gl.drawArrays(gl.TRIANGLES, 0, 3);
    };
  }
}
