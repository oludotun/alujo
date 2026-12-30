// One instanced quad per item. The clip shader draws its waveform analytically.
@group(0) @binding(0) var<uniform> view: vec4f;

struct Out {
    @builtin(position) position: vec4f,
    @location(0) uv: vec2f,
    @location(1) @interpolate(flat) clip: u32,
}
@vertex fn vs(@builtin(vertex_index) v:u32, @builtin(instance_index) i:u32) -> Out {
    let corners = array<vec2f,6>(vec2f(0,0),vec2f(0,1),vec2f(1,0),vec2f(1,0),vec2f(0,1),vec2f(1,1));
    var o:Out;
    o.uv = corners[v];
    let note = i - 2000u;
    var xy:vec2f;
    if i < 2000u {
        xy=vec2f(96.0 + (f32(i%20u)*59.0 + o.uv.x*57.0)*view.x-view.y,32.0+f32(i/20u)*4.0+o.uv.y*3.0);
        o.clip=1u;
    } else {
        xy=vec2f(96.0+(f32(note%125u)*9.45+o.uv.x*7.0)*view.x-view.y,470.0+f32((note/125u+note*17u)%80u)*4.0+o.uv.y*3.0);
        o.clip=0u;
    }
    o.position=vec4f(xy/vec2f(640.0,-400.0)+vec2f(-1,1),0,1);
    return o;
}
@fragment fn fs(input:Out) -> @location(0) vec4f {
    if input.clip==0u {return vec4f(1.,0.718,0.396,1.);}
    let wave=array<f32,8>(1.,0.,3.,1.,2.,0.,2.,1.);
    let x=input.uv.x*7.;
    let j=min(6u,u32(x));
    let y=mix(wave[j],wave[j+1u],fract(x));
    let weight=clamp(1.-abs(input.uv.y*3.-y),0.,1.);
    return mix(vec4f(0.137,0.376,0.55,1.),vec4f(0.51,0.86,0.98,1.),weight);
}
