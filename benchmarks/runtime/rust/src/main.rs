//! The runtime benchmark of `../ebe` in Rust, with no dependencies: the vector types are
//! written out the way `core::math3d` (and glam) computes them, and the map is the standard
//! library's `HashMap` with its default hasher. There is no inflate benchmark here.

use std::collections::HashMap;
use std::ops::{Add, Mul, Sub};
use std::time::Instant;

fn main() {
    let only: Vec<String> = std::env::args().skip(1).collect();
    let wanted = |name: &str| only.is_empty() || only.iter().any(|o| o == name);
    let benches: [(&str, fn() -> f64); 6] =
        [("vec3", vec3_scalar), ("vec3a", vec3_simd), ("mesh", mesh), ("physics", physics), ("push", push), ("map", map)];
    for (name, run) in benches {
        if wanted(name) {
            let start = Instant::now();
            let check = run();
            println!("{:<8} {:>8.1} ms   check {:.6e}", name, start.elapsed().as_secs_f64() * 1000.0, check);
        }
    }
}

struct Lcg {
    state: u64,
}

impl Lcg {
    fn next(&mut self) -> f32 {
        self.state = self.state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.state >> 40) as f32 / 16777216.0
    }
}

#[derive(Clone, Copy)]
struct Vec3 {
    x: f32,
    y: f32,
    z: f32,
}

impl Vec3 {
    fn new(x: f32, y: f32, z: f32) -> Vec3 {
        Vec3 { x, y, z }
    }
    fn dot(self, r: Vec3) -> f32 {
        self.x * r.x + self.y * r.y + self.z * r.z
    }
    fn cross(self, r: Vec3) -> Vec3 {
        Vec3::new(self.y * r.z - self.z * r.y, self.z * r.x - self.x * r.z, self.x * r.y - self.y * r.x)
    }
    fn length(self) -> f32 {
        self.dot(self).sqrt()
    }
    fn normalize(self) -> Vec3 {
        self * (1.0 / self.length())
    }
}

impl Add for Vec3 {
    type Output = Vec3;
    fn add(self, r: Vec3) -> Vec3 {
        Vec3::new(self.x + r.x, self.y + r.y, self.z + r.z)
    }
}

impl Sub for Vec3 {
    type Output = Vec3;
    fn sub(self, r: Vec3) -> Vec3 {
        Vec3::new(self.x - r.x, self.y - r.y, self.z - r.z)
    }
}

impl Mul<f32> for Vec3 {
    type Output = Vec3;
    fn mul(self, s: f32) -> Vec3 {
        Vec3::new(self.x * s, self.y * s, self.z * s)
    }
}

/// Four lanes, as `Vec3A` is: the compiler may use SIMD for it.
#[derive(Clone, Copy)]
#[repr(C, align(16))]
struct Vec3A([f32; 4]);

impl Vec3A {
    fn new(x: f32, y: f32, z: f32) -> Vec3A {
        Vec3A([x, y, z, 0.0])
    }
    fn dot(self, r: Vec3A) -> f32 {
        self.0[0] * r.0[0] + self.0[1] * r.0[1] + self.0[2] * r.0[2]
    }
    fn cross(self, r: Vec3A) -> Vec3A {
        let (a, b) = (self.0, r.0);
        Vec3A::new(a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0])
    }
    fn normalize(self) -> Vec3A {
        self * (1.0 / self.dot(self).sqrt())
    }
}

impl Add for Vec3A {
    type Output = Vec3A;
    fn add(self, r: Vec3A) -> Vec3A {
        Vec3A([self.0[0] + r.0[0], self.0[1] + r.0[1], self.0[2] + r.0[2], self.0[3] + r.0[3]])
    }
}

impl Mul<f32> for Vec3A {
    type Output = Vec3A;
    fn mul(self, s: f32) -> Vec3A {
        Vec3A([self.0[0] * s, self.0[1] * s, self.0[2] * s, self.0[3] * s])
    }
}

#[derive(Clone, Copy)]
struct Quat {
    x: f32,
    y: f32,
    z: f32,
    w: f32,
}

impl Quat {
    const IDENTITY: Quat = Quat { x: 0.0, y: 0.0, z: 0.0, w: 1.0 };

    fn from_scaled_axis(v: Vec3) -> Quat {
        let length = v.length();
        if length == 0.0 {
            return Quat::IDENTITY;
        }
        let axis = v * (1.0 / length);
        let (s, c) = (length * 0.5).sin_cos();
        Quat { x: axis.x * s, y: axis.y * s, z: axis.z * s, w: c }
    }
    fn normalize(self) -> Quat {
        let inv = 1.0 / (self.x * self.x + self.y * self.y + self.z * self.z + self.w * self.w).sqrt();
        Quat { x: self.x * inv, y: self.y * inv, z: self.z * inv, w: self.w * inv }
    }
    fn mul_vec3(self, r: Vec3) -> Vec3 {
        let b = Vec3::new(self.x, self.y, self.z);
        let b2 = b.dot(b);
        r * (self.w * self.w - b2) + b * (r.dot(b) * 2.0) + b.cross(r) * (self.w * 2.0)
    }
    fn mul_quat(self, r: Quat) -> Quat {
        let (x0, y0, z0, w0) = (self.x, self.y, self.z, self.w);
        let (x1, y1, z1, w1) = (r.x, r.y, r.z, r.w);
        Quat {
            x: w0 * x1 + x0 * w1 + y0 * z1 - z0 * y1,
            y: w0 * y1 - x0 * z1 + y0 * w1 + z0 * x1,
            z: w0 * z1 + x0 * y1 - y0 * x1 + z0 * w1,
            w: w0 * w1 - x0 * x1 - y0 * y1 - z0 * z1,
        }
    }
}

fn vec3_scalar() -> f64 {
    let mut a = Vec3::new(0.3, 0.5, 0.7);
    let b = Vec3::new(-0.2, 0.9, 0.1);
    let mut sum = 0.0;
    for k in 0..20000000 {
        let c = a.cross(b) + a * 0.5;
        a = (c + Vec3::new(0.001 * (k % 7) as f32, 0.0, 0.002)).normalize();
        sum += a.dot(b) as f64;
    }
    sum
}

fn vec3_simd() -> f64 {
    let mut a = Vec3A::new(0.3, 0.5, 0.7);
    let b = Vec3A::new(-0.2, 0.9, 0.1);
    let mut sum = 0.0;
    for k in 0..20000000 {
        let c = a.cross(b) + a * 0.5;
        a = (c + Vec3A::new(0.001 * (k % 7) as f32, 0.0, 0.002)).normalize();
        sum += a.dot(b) as f64;
    }
    sum
}

fn mesh() -> f64 {
    let n = 256usize;
    let mut check = 0.0;
    for round in 0..20 {
        let mut heights: Vec<f32> = Vec::with_capacity(n * n);
        let mut rng = Lcg { state: round as u64 };
        for _ in 0..n * n {
            heights.push(rng.next() * 4.0);
        }
        let mut positions: Vec<f32> = Vec::with_capacity(n * n * 3);
        let mut normals: Vec<f32> = Vec::with_capacity(n * n * 3);
        let mut uvs: Vec<f32> = Vec::with_capacity(n * n * 2);
        for z in 0..n {
            for x in 0..n {
                let h = heights[z * n + x];
                positions.push(x as f32);
                positions.push(h);
                positions.push(z as f32);
                let left = heights[z * n + if x > 0 { x - 1 } else { x }];
                let right = heights[z * n + if x + 1 < n { x + 1 } else { x }];
                let down = heights[(if z > 0 { z - 1 } else { z }) * n + x];
                let up = heights[(if z + 1 < n { z + 1 } else { z }) * n + x];
                let normal = Vec3::new(left - right, 2.0, down - up).normalize();
                normals.push(normal.x);
                normals.push(normal.y);
                normals.push(normal.z);
                uvs.push(x as f32 / n as f32);
                uvs.push(z as f32 / n as f32);
            }
        }
        let mut indices: Vec<u32> = Vec::with_capacity((n - 1) * (n - 1) * 6);
        for z in 0..n - 1 {
            for x in 0..n - 1 {
                let i = (z * n + x) as u32;
                let w = n as u32;
                indices.extend_from_slice(&[i, i + w, i + 1, i + 1, i + w, i + w + 1]);
            }
        }
        check += normals[n * n + 7] as f64 + positions[3 * 1000 + 1] as f64 + uvs[77] as f64 + indices[indices.len() - 1] as f64;
    }
    check
}

#[derive(Clone, Copy)]
struct Body {
    position: Vec3,
    velocity: Vec3,
    rotation: Quat,
    spin: Vec3,
}

fn physics() -> f64 {
    let dt = 1.0 / 64.0;
    let mut bodies: Vec<Body> = (0..8)
        .map(|i| Body {
            position: Vec3::new(i as f32 * 2.0, 1.0 + i as f32 * 0.1, 0.0),
            velocity: Vec3::new(1.0, 0.0, 0.5),
            rotation: Quat::IDENTITY,
            spin: Vec3::new(0.1, 0.2 * i as f32, 0.05),
        })
        .collect();
    for _ in 0..100000 {
        for b in bodies.iter_mut() {
            let mut force = Vec3::new(0.0, -9.81, 0.0) - b.velocity * 0.1;
            let depth = 0.5 - b.position.y;
            if depth > 0.0 {
                force = force + Vec3::new(0.0, depth * 400.0 - b.velocity.y * 20.0, 0.0);
            }
            let forward = b.rotation.mul_vec3(Vec3::new(0.0, 0.0, -1.0));
            force = force + forward * 2.0;
            b.velocity = b.velocity + force * dt;
            b.position = b.position + b.velocity * dt;
            let turn = Quat::from_scaled_axis(b.spin * dt);
            b.rotation = turn.mul_quat(b.rotation).normalize();
        }
    }
    bodies.iter().map(|b| (b.position.x + b.position.y + b.position.z + b.rotation.w) as f64).sum()
}

fn push() -> f64 {
    let mut v: Vec<u32> = Vec::new();
    for i in 0..50000000u32 {
        v.push(i ^ 0x5A5A);
    }
    v.iter().map(|x| *x as u64).sum::<u64>() as f64
}

fn map() -> f64 {
    let mut m: HashMap<u64, u64> = HashMap::new();
    let mut key: u64 = 1;
    for i in 0..1000000 {
        key = key.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        m.insert(key >> 16, i);
    }
    let mut sum: u64 = 0;
    key = 1;
    for _ in 0..1000000 {
        key = key.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        sum += m[&(key >> 16)];
        sum += m[&(key >> 16)];
    }
    sum as f64
}
