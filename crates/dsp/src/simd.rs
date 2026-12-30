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
    pub fn native() -> Self {
        *Self::supported().last().unwrap()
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
    pub fn add(self, b: Self, k: Backend) -> Self {
        self.apply(b, b, k, Op::Add)
    }
    pub fn sub(self, b: Self, k: Backend) -> Self {
        self.apply(b, b, k, Op::Sub)
    }
    pub fn mul(self, b: Self, k: Backend) -> Self {
        self.apply(b, b, k, Op::Mul)
    }
    pub fn div(self, b: Self, k: Backend) -> Self {
        self.apply(b, b, k, Op::Div)
    }
    pub fn sqrt(self, k: Backend) -> Self {
        self.apply(self, self, k, Op::Sqrt)
    }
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
