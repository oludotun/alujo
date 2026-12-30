//! Fixed width, runtime dispatch. All paths operate on finite audio samples.
#[cfg(target_arch = "aarch64")]
use core::arch::aarch64::*;
#[cfg(target_arch = "x86_64")]
use core::arch::x86_64::*;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Scalar,
    #[cfg(target_arch = "x86_64")]
    Sse2,
    #[cfg(target_arch = "x86_64")]
    Avx2,
    #[cfg(target_arch = "aarch64")]
    Neon,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Backend(Kind);
impl Backend {
    pub const SCALAR: Self = Self(Kind::Scalar);
    pub fn supported() -> Vec<Self> {
        let mut out = vec![Self::SCALAR];
        #[cfg(target_arch = "x86_64")]
        {
            out.push(Self(Kind::Sse2));
            if is_x86_feature_detected!("avx2") {
                out.push(Self(Kind::Avx2));
            }
        }
        #[cfg(target_arch = "aarch64")]
        if std::arch::is_aarch64_feature_detected!("neon") {
            out.push(Self(Kind::Neon));
        }
        out
    }
    /// Vectorize across frames. Never reorder contributors or fuse multiply and add.
    pub fn accumulate_stereo<const N: usize>(
        self,
        dst: &mut [[f64; 2]; N],
        src: &[[f32; 2]; N],
        gain: f64,
    ) {
        #[cfg(target_arch = "x86_64")]
        if self.0 == Kind::Avx2 {
            // SAFETY: only supported() can construct the Avx2 backend after detection.
            unsafe { accumulate_avx(dst, src, gain) };
            return;
        }
        for (d, s) in dst.iter_mut().zip(src) {
            d[0] += f64::from(s[0]) * gain;
            d[1] += f64::from(s[1]) * gain;
        }
    }
    pub fn native() -> Self {
        *Self::supported().last().unwrap()
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn accumulate_avx<const N: usize>(dst: &mut [[f64; 2]; N], src: &[[f32; 2]; N], gain: f64) {
    let scale = _mm256_set1_pd(gain);
    for (d, s) in dst.chunks_exact_mut(2).zip(src.chunks_exact(2)) {
        // SAFETY: each chunk contains four contiguous values with no padding.
        // The chunks do not alias. Loads and stores accept unaligned addresses.
        unsafe {
            let ptr = d.as_mut_ptr().cast::<f64>();
            let input = _mm256_cvtps_pd(_mm_loadu_ps(s.as_ptr().cast::<f32>()));
            let sum = _mm256_add_pd(_mm256_loadu_pd(ptr), _mm256_mul_pd(input, scale));
            _mm256_storeu_pd(ptr, sum);
        }
    }
    if N % 2 == 1 {
        for (d, s) in dst[N - 1].iter_mut().zip(src[N - 1]) {
            *d += f64::from(s) * gain;
        }
    }
}

#[test]
fn stereo_mix_retains_scalar_rounding_and_tail() {
    let src: [[f32; 2]; 65] =
        std::array::from_fn(|i| [i as f32 * 0.023 - 0.7, -0.221 / (i + 1) as f32]);
    let mix = |backend: Backend| {
        let mut out = [[0.023, -0.934]; 65];
        for gain in [0.923457891, -0.672182, 0.711] {
            backend.accumulate_stereo(&mut out, &src, gain);
        }
        out.map(|p| p.map(f64::to_bits))
    };
    for b in Backend::supported() {
        assert_eq!(mix(b), mix(Backend::SCALAR));
    }
}

#[derive(Clone, Copy, Debug)]
pub struct F32x8(pub [f32; 8]);
#[derive(Clone, Copy)]
enum Op {
    Add,
    Sub,
    Mul,
    Div,
    Sqrt,
    Lt,
    Select,
}
impl F32x8 {
    #[inline]
    pub fn sum(self) -> f32 {
        let x = self.0;
        ((x[0] + x[1]) + (x[2] + x[3])) + ((x[4] + x[5]) + (x[6] + x[7]))
    }
    pub fn to_int(self) -> [i32; 8] {
        self.0.map(|v| v as i32)
    }
    pub fn from_int(x: [i32; 8]) -> Self {
        Self(x.map(|v| v as f32))
    }
    #[inline]
    pub fn add(self, b: Self, k: Backend) -> Self {
        self.apply(b, b, k, Op::Add)
    }
    #[inline]
    pub fn sub(self, b: Self, k: Backend) -> Self {
        self.apply(b, b, k, Op::Sub)
    }
    #[inline]
    pub fn mul(self, b: Self, k: Backend) -> Self {
        self.apply(b, b, k, Op::Mul)
    }
    #[inline]
    pub fn div(self, b: Self, k: Backend) -> Self {
        self.apply(b, b, k, Op::Div)
    }
    #[inline]
    pub fn sqrt(self, k: Backend) -> Self {
        self.apply(self, self, k, Op::Sqrt)
    }
    #[inline]
    pub fn lt(self, b: Self, k: Backend) -> Mask {
        Mask(self.apply(b, b, k, Op::Lt))
    }
    #[inline(always)]
    fn apply(self, b: Self, c: Self, k: Backend, op: Op) -> Self {
        match k.0 {
            Kind::Scalar => Self(std::array::from_fn(|i| {
                let (x, y, z) = (self.0[i], b.0[i], c.0[i]);
                match op {
                    Op::Add => x + y,
                    Op::Sub => x - y,
                    Op::Mul => x * y,
                    Op::Div => x / y,
                    Op::Sqrt => x.sqrt(),
                    Op::Lt => f32::from_bits(if x < y { u32::MAX } else { 0 }),
                    Op::Select => {
                        if x.to_bits() != 0 {
                            y
                        } else {
                            z
                        }
                    }
                }
            })),
            // SAFETY: private backend variants are only constructed on supported CPUs.
            #[cfg(target_arch = "x86_64")]
            Kind::Sse2 => unsafe { sse(self, b, c, op) },
            #[cfg(target_arch = "x86_64")]
            Kind::Avx2 => unsafe { avx(self, b, c, op) },
            #[cfg(target_arch = "aarch64")]
            Kind::Neon => unsafe { neon(self, b, c, op) },
        }
    }
}
pub struct Mask(F32x8);
impl Mask {
    #[inline]
    pub fn select(self, yes: F32x8, no: F32x8, k: Backend) -> F32x8 {
        self.0.apply(yes, no, k, Op::Select)
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn avx(a: F32x8, b: F32x8, c: F32x8, op: Op) -> F32x8 {
    let mut out = F32x8([0.; 8]);
    // SAFETY: each unaligned load/store spans one entire eight-element array.
    unsafe {
        let x = _mm256_loadu_ps(a.0.as_ptr());
        let y = _mm256_loadu_ps(b.0.as_ptr());
        let z = _mm256_loadu_ps(c.0.as_ptr());
        let r = match op {
            Op::Add => _mm256_add_ps(x, y),
            Op::Sub => _mm256_sub_ps(x, y),
            Op::Mul => _mm256_mul_ps(x, y),
            Op::Div => _mm256_div_ps(x, y),
            Op::Sqrt => _mm256_sqrt_ps(x),
            Op::Lt => _mm256_cmp_ps::<_CMP_LT_OQ>(x, y),
            Op::Select => _mm256_blendv_ps(z, y, x),
        };
        _mm256_storeu_ps(out.0.as_mut_ptr(), r);
    }
    out
}
#[cfg(target_arch = "x86_64")]
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn sse(a: F32x8, b: F32x8, c: F32x8, op: Op) -> F32x8 {
    let mut out = F32x8([0.; 8]);
    for i in [0, 4] {
        // SAFETY: both offsets leave at least four elements in every array.
        unsafe {
            let x = _mm_loadu_ps(a.0.as_ptr().add(i));
            let y = _mm_loadu_ps(b.0.as_ptr().add(i));
            let z = _mm_loadu_ps(c.0.as_ptr().add(i));
            let r = match op {
                Op::Add => _mm_add_ps(x, y),
                Op::Sub => _mm_sub_ps(x, y),
                Op::Mul => _mm_mul_ps(x, y),
                Op::Div => _mm_div_ps(x, y),
                Op::Sqrt => _mm_sqrt_ps(x),
                Op::Lt => _mm_cmplt_ps(x, y),
                Op::Select => _mm_or_ps(_mm_and_ps(x, y), _mm_andnot_ps(x, z)),
            };
            _mm_storeu_ps(out.0.as_mut_ptr().add(i), r);
        }
    }
    out
}
#[cfg(target_arch = "aarch64")]
#[inline]
#[target_feature(enable = "neon")]
unsafe fn neon(a: F32x8, b: F32x8, c: F32x8, op: Op) -> F32x8 {
    let mut out = F32x8([0.; 8]);
    for i in [0, 4] {
        // SAFETY: loads and stores use two complete four-lane halves.
        unsafe {
            let x = vld1q_f32(a.0.as_ptr().add(i));
            let y = vld1q_f32(b.0.as_ptr().add(i));
            let z = vld1q_f32(c.0.as_ptr().add(i));
            let r = match op {
                Op::Add => vaddq_f32(x, y),
                Op::Sub => vsubq_f32(x, y),
                Op::Mul => vmulq_f32(x, y),
                Op::Div => vdivq_f32(x, y),
                Op::Sqrt => vsqrtq_f32(x),
                Op::Lt => vreinterpretq_f32_u32(vcltq_f32(x, y)),
                Op::Select => vbslq_f32(vreinterpretq_u32_f32(x), y, z),
            };
            vst1q_f32(out.0.as_mut_ptr().add(i), r);
        }
    }
    out
}

// Dispatch once per 64 frames. Vector lanes are adjacent samples so the
// reduction across delay lines keeps exactly the scalar tree and rounding.
impl Backend {
    pub fn stereo_return(self, taps: &[[f64; 64]; 8], out: &mut [[f32; 2]; 64]) {
        #[cfg(target_arch = "x86_64")]
        if self.0 == Kind::Avx2 {
            // SAFETY: construction of the backend checks CPU support.
            return unsafe { return_avx(taps, out) };
        }
        // LLVM can vectorize the fixed tree at the target baseline width.
        return_block(taps, out);
    }
    pub fn send(self, group: &[f32; 64], drums: &[f32; 64], output: &mut [f32; 64]) {
        #[cfg(target_arch = "x86_64")]
        if self.0 == Kind::Avx2 {
            // SAFETY: the runtime feature check precedes backend construction.
            return unsafe { send_avx(group, drums, output) };
        }
        match self.0 {
            #[cfg(target_arch = "x86_64")]
            Kind::Sse2 => send_native(Self(Kind::Sse2), group, drums, output),
            #[cfg(target_arch = "aarch64")]
            Kind::Neon => send_native(Self(Kind::Neon), group, drums, output),
            _ => send_block(group, drums, output),
        }
    }
}

#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
#[inline(always)]
fn send_native(backend: Backend, group: &[f32; 64], drums: &[f32; 64], output: &mut [f32; 64]) {
    // Statically known backend folds away the individual operation switches.
    for i in (0..64).step_by(8) {
        let load = |src: &[f32; 64]| F32x8(src[i..i + 8].try_into().unwrap());
        let tap = load(drums).mul(F32x8([0.28; 8]), backend);
        output[i..i + 8].copy_from_slice(&load(group).add(tap, backend).0);
    }
}

#[inline(always)]
fn send_block(group: &[f32; 64], drums: &[f32; 64], output: &mut [f32; 64]) {
    for i in 0..64 {
        output[i] = group[i] + drums[i] * 0.28;
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn send_avx(group: &[f32; 64], drums: &[f32; 64], output: &mut [f32; 64]) {
    send_block(group, drums, output);
}

#[inline(always)]
fn return_block(taps: &[[f64; 64]; 8], out: &mut [[f32; 2]; 64]) {
    for (i, frame) in out.iter_mut().enumerate() {
        let x = F32x8(std::array::from_fn(|k| taps[k][i] as f32));
        *frame = [0, 1].map(|side| {
            F32x8(std::array::from_fn(|k| {
                x.0[k] * if k % 2 == side { 0.17 } else { 0.04 }
            }))
            .sum()
        });
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn return_avx(taps: &[[f64; 64]; 8], out: &mut [[f32; 2]; 64]) {
    return_block(taps, out);
}
