// Fits linearly transformed cosines to ebegine's specular lobe, after Heitz, Dupuy, Hill
// and Neubelt, "Real-Time Polygonal-Light Shading with Linearly Transformed Cosines"
// (2016), and writes the two tables a shader reads:
//
//   ltc_fit OUT        writes 64 x 64 x 8 floats (little endian) to OUT: for each of 64
//                      rows (sqrt(1 - n.v), 0 to 1) and 64 columns (roughness, 0 to 1),
//                      the inverse matrix's four numbers (m00, m02, m20, m22, after it is
//                      divided by its m11), then the lobe's size, its size weighted by
//                      Schlick's (1 - v.h)^5, nothing, and for the same row and column
//                      taken as (how much of a sphere's light is over the horizon: the
//                      cosine of where its middle is, -1 to 1, in the column; its form
//                      factor, 0 to 1, in the row) the part of its form factor that the
//                      horizon leaves.
//
// The lobe is the one ebegine's `brdf` has for lights at points: GGX with alpha =
// roughness squared, and Schlick's Smith term with k = (roughness + 1)^2 / 8.
//
//   cc -O2 -o ltc_fit ltc_fit.c -lm

#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define N 64
#define SAMPLES 32
#define PI 3.14159265358979323846
#define MIN_ALPHA 0.00001

typedef struct { double x, y, z; } v3;
typedef struct { double m[3][3]; } m3; // m[row][column]

static v3 v(double x, double y, double z) { v3 r = { x, y, z }; return r; }
static v3 add(v3 a, v3 b) { return v(a.x + b.x, a.y + b.y, a.z + b.z); }
static v3 scale(v3 a, double s) { return v(a.x * s, a.y * s, a.z * s); }
static double dot(v3 a, v3 b) { return a.x * b.x + a.y * b.y + a.z * b.z; }
static double length(v3 a) { return sqrt(dot(a, a)); }
static v3 normalize(v3 a) { return scale(a, 1.0 / length(a)); }
static v3 mul(const m3 *m, v3 a) {
    return v(m->m[0][0] * a.x + m->m[0][1] * a.y + m->m[0][2] * a.z,
             m->m[1][0] * a.x + m->m[1][1] * a.y + m->m[1][2] * a.z,
             m->m[2][0] * a.x + m->m[2][1] * a.y + m->m[2][2] * a.z);
}
static double det(const m3 *a) {
    const double (*m)[3] = a->m;
    return m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0]) + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0]);
}
static m3 inverse(const m3 *a) {
    const double (*m)[3] = a->m;
    double d = det(a);
    m3 r;
    r.m[0][0] = (m[1][1] * m[2][2] - m[1][2] * m[2][1]) / d;
    r.m[0][1] = (m[0][2] * m[2][1] - m[0][1] * m[2][2]) / d;
    r.m[0][2] = (m[0][1] * m[1][2] - m[0][2] * m[1][1]) / d;
    r.m[1][0] = (m[1][2] * m[2][0] - m[1][0] * m[2][2]) / d;
    r.m[1][1] = (m[0][0] * m[2][2] - m[0][2] * m[2][0]) / d;
    r.m[1][2] = (m[0][2] * m[1][0] - m[0][0] * m[1][2]) / d;
    r.m[2][0] = (m[1][0] * m[2][1] - m[1][1] * m[2][0]) / d;
    r.m[2][1] = (m[0][1] * m[2][0] - m[0][0] * m[2][1]) / d;
    r.m[2][2] = (m[0][0] * m[1][1] - m[0][1] * m[1][0]) / d;
    return r;
}

// the lobe times the cosine of the light's angle, and the density its samples have
static double brdf_eval(v3 V, v3 L, double roughness, double *pdf) {
    if (V.z <= 0.0) {
        *pdf = 0.0;
        return 0.0;
    }
    double alpha = roughness * roughness;
    if (alpha < MIN_ALPHA) alpha = MIN_ALPHA;
    v3 H = normalize(add(V, L));
    double nh = H.z, vh = dot(V, H);
    double a2 = alpha * alpha;
    double d = nh * nh * (a2 - 1.0) + 1.0;
    double D = a2 / (PI * d * d);
    *pdf = vh > 0.0 ? fabs(D * nh / (4.0 * vh)) : 0.0;
    if (L.z <= 0.0) return 0.0;
    double k = (roughness + 1.0) * (roughness + 1.0) / 8.0;
    double G = (V.z / (V.z * (1.0 - k) + k)) * (L.z / (L.z * (1.0 - k) + k));
    return D * G / (4.0 * V.z);
}

static v3 brdf_sample(v3 V, double roughness, double u1, double u2) {
    double alpha = roughness * roughness;
    if (alpha < MIN_ALPHA) alpha = MIN_ALPHA;
    double phi = 2.0 * PI * u1;
    double r = alpha * sqrt(u2 / (1.0 - u2));
    v3 H = normalize(v(r * cos(phi), r * sin(phi), 1.0));
    return add(scale(V, -1.0), scale(H, 2.0 * dot(H, V)));
}

typedef struct {
    double magnitude, fresnel;
    double m11, m22, m13;
    v3 X, Y, Z;
    m3 M, invM;
    double detM;
} Ltc;

static void ltc_update(Ltc *l) {
    // [X Y Z] times (m11 0 m13; 0 m22 0; 0 0 1)
    v3 c0 = scale(l->X, l->m11);
    v3 c1 = scale(l->Y, l->m22);
    v3 c2 = add(scale(l->X, l->m13), l->Z);
    l->M.m[0][0] = c0.x; l->M.m[1][0] = c0.y; l->M.m[2][0] = c0.z;
    l->M.m[0][1] = c1.x; l->M.m[1][1] = c1.y; l->M.m[2][1] = c1.z;
    l->M.m[0][2] = c2.x; l->M.m[1][2] = c2.y; l->M.m[2][2] = c2.z;
    l->invM = inverse(&l->M);
    l->detM = fabs(det(&l->M));
}

static double ltc_eval(const Ltc *l, v3 L) {
    v3 original = normalize(mul(&l->invM, L));
    v3 back = mul(&l->M, original);
    double len = length(back);
    double jacobian = l->detM / (len * len * len);
    double D = original.z > 0.0 ? original.z / PI : 0.0;
    return l->magnitude * D / jacobian;
}

static v3 ltc_sample(const Ltc *l, double u1, double u2) {
    double theta = acos(sqrt(u1));
    double phi = 2.0 * PI * u2;
    return normalize(mul(&l->M, v(sin(theta) * cos(phi), sin(theta) * sin(phi), cos(theta))));
}

static void average_terms(v3 V, double roughness, double *norm, double *fresnel, v3 *direction) {
    double n = 0.0, f = 0.0;
    v3 d = v(0.0, 0.0, 0.0);
    const int count = 64;
    for (int j = 0; j < count; j++) {
        for (int i = 0; i < count; i++) {
            double u1 = (i + 0.5) / count, u2 = (j + 0.5) / count;
            v3 L = brdf_sample(V, roughness, u1, u2);
            double pdf;
            double e = brdf_eval(V, L, roughness, &pdf);
            if (pdf > 0.0) {
                double weight = e / pdf;
                v3 H = normalize(add(V, L));
                double vh = dot(V, H);
                if (vh < 0.0) vh = 0.0;
                n += weight;
                f += weight * pow(1.0 - vh, 5.0);
                d = add(d, scale(L, weight));
            }
        }
    }
    *norm = n / (count * count);
    *fresnel = f / (count * count);
    d.y = 0.0;
    *direction = normalize(d);
}

static double fit_error(const Ltc *l, v3 V, double roughness) {
    double error = 0.0;
    for (int j = 0; j < SAMPLES; j++) {
        for (int i = 0; i < SAMPLES; i++) {
            double u1 = (i + 0.5) / SAMPLES, u2 = (j + 0.5) / SAMPLES;
            for (int which = 0; which < 2; which++) {
                v3 L = which == 0 ? ltc_sample(l, u1, u2) : brdf_sample(V, roughness, u1, u2);
                double pdf_brdf;
                double eb = brdf_eval(V, L, roughness, &pdf_brdf);
                double el = ltc_eval(l, L);
                double pdf_ltc = el / l->magnitude;
                double e = fabs(eb - el);
                e = e * e * e;
                if (pdf_ltc + pdf_brdf > 0.0) error += e / (pdf_ltc + pdf_brdf);
            }
        }
    }
    return error / (SAMPLES * SAMPLES);
}

typedef struct {
    Ltc *ltc;
    v3 V;
    double roughness;
    int isotropic;
} Fit;

static double fit_at(Fit *fit, const double *p) {
    Ltc *l = fit->ltc;
    l->m11 = p[0] > 1e-7 ? p[0] : 1e-7;
    l->m22 = p[1] > 1e-7 ? p[1] : 1e-7;
    l->m13 = p[2];
    if (fit->isotropic) {
        l->m22 = l->m11;
        l->m13 = 0.0;
    }
    ltc_update(l);
    return fit_error(l, fit->V, fit->roughness);
}

// Nelder and Mead's downhill simplex over three numbers
static void nelder_mead(Fit *fit, const double *start, double delta, double tolerance, int most, double *best) {
    enum { D = 3, P = 4 };
    double s[P][D], f[P];
    for (int i = 0; i < P; i++) {
        memcpy(s[i], start, sizeof(double) * D);
        if (i > 0) s[i][i - 1] += delta;
        f[i] = fit_at(fit, s[i]);
    }
    int lo = 0;
    for (int iteration = 0; iteration < most; iteration++) {
        int hi = 0, next = 0;
        lo = 0;
        for (int i = 1; i < P; i++) {
            if (f[i] < f[lo]) lo = i;
            if (f[i] > f[hi]) hi = i;
        }
        next = lo;
        for (int i = 0; i < P; i++) {
            if (i != hi && f[i] > f[next]) next = i;
        }
        double a = fabs(f[lo]), b = fabs(f[hi]);
        if (2.0 * fabs(a - b) < (a + b) * tolerance) break;
        double o[D] = { 0.0, 0.0, 0.0 };
        for (int i = 0; i < P; i++) {
            if (i == hi) continue;
            for (int k = 0; k < D; k++) o[k] += s[i][k] / (P - 1);
        }
        double r[D], e[D], c[D];
        for (int k = 0; k < D; k++) r[k] = o[k] + (o[k] - s[hi][k]);
        double fr = fit_at(fit, r);
        if (fr < f[next]) {
            if (fr < f[lo]) {
                for (int k = 0; k < D; k++) e[k] = o[k] + 2.0 * (o[k] - s[hi][k]);
                double fe = fit_at(fit, e);
                if (fe < fr) {
                    memcpy(s[hi], e, sizeof e);
                    f[hi] = fe;
                    continue;
                }
            }
            memcpy(s[hi], r, sizeof r);
            f[hi] = fr;
            continue;
        }
        for (int k = 0; k < D; k++) c[k] = o[k] + 0.5 * (s[hi][k] - o[k]);
        double fc = fit_at(fit, c);
        if (fc < f[hi]) {
            memcpy(s[hi], c, sizeof c);
            f[hi] = fc;
            continue;
        }
        for (int i = 0; i < P; i++) {
            if (i == lo) continue;
            for (int k = 0; k < D; k++) s[i][k] = s[lo][k] + 0.5 * (s[i][k] - s[lo][k]);
            f[i] = fit_at(fit, s[i]);
        }
    }
    lo = 0;
    for (int i = 1; i < P; i++) {
        if (f[i] < f[lo]) lo = i;
    }
    memcpy(best, s[lo], sizeof(double) * D);
}

// The part of the form factor of a sphere that is over the horizon: the sphere's middle
// is at the cosine `z` from the normal, and it covers `len` of the cosine-weighted
// hemisphere when it is overhead (the square of the sine of its half angle).
static double sphere_over_horizon(double z, double len) {
    if (len <= 0.0) return z > 0.0 ? z : 0.0;
    double sigma = asin(sqrt(len));
    double omega = acos(z);
    // the cap's own frame: around +Z, then leaned by omega about Y
    const int steps = 192;
    double sum = 0.0;
    double least = cos(sigma);
    for (int j = 0; j < steps; j++) {
        double c = least + (1.0 - least) * (j + 0.5) / steps;
        double sn = sqrt(1.0 - c * c);
        for (int i = 0; i < steps; i++) {
            double phi = 2.0 * PI * (i + 0.5) / steps;
            double x = sn * cos(phi), zz = c;
            double up = zz * cos(omega) - x * sin(omega);
            if (up > 0.0) sum += up;
        }
    }
    // each sample stands for the same solid angle
    double solid = 2.0 * PI * (1.0 - least) / (steps * steps);
    return sum * solid / (PI * len);
}

int main(int argc, char **argv) {
    if (argc < 2) {
        fprintf(stderr, "ltc_fit OUT\n");
        return 2;
    }
    static m3 tab[N * N];
    static double mag[N * N], fres[N * N];
    Ltc ltc;
    memset(&ltc, 0, sizeof ltc);
    for (int a = N - 1; a >= 0; a--) {
        for (int t = 0; t < N; t++) {
            double x = (double)t / (N - 1);
            double ct = 1.0 - x * x;
            double theta = acos(ct);
            if (theta > 1.57) theta = 1.57;
            v3 V = v(sin(theta), 0.0, cos(theta));
            double roughness = (double)a / (N - 1);
            v3 direction;
            average_terms(V, roughness, &ltc.magnitude, &ltc.fresnel, &direction);
            int isotropic;
            if (t == 0) {
                ltc.X = v(1.0, 0.0, 0.0);
                ltc.Y = v(0.0, 1.0, 0.0);
                ltc.Z = v(0.0, 0.0, 1.0);
                if (a == N - 1) {
                    ltc.m11 = 1.0;
                    ltc.m22 = 1.0;
                } else {
                    // from the fit of the roughness above
                    const m3 *above = &tab[a + 1 + t * N];
                    ltc.m11 = above->m[0][0] > MIN_ALPHA ? above->m[0][0] : MIN_ALPHA;
                    ltc.m22 = above->m[1][1] > MIN_ALPHA ? above->m[1][1] : MIN_ALPHA;
                }
                ltc.m13 = 0.0;
                ltc_update(&ltc);
                isotropic = 1;
            } else {
                // from the fit of the angle before, around the middle of this lobe
                ltc.X = v(direction.z, 0.0, -direction.x);
                ltc.Y = v(0.0, 1.0, 0.0);
                ltc.Z = direction;
                ltc_update(&ltc);
                isotropic = 0;
            }
            Fit fit = { &ltc, V, roughness, isotropic };
            double start[3] = { ltc.m11, ltc.m22, ltc.m13 };
            double best[3];
            nelder_mead(&fit, start, 0.05, 1e-5, 100, best);
            fit_at(&fit, best);
            tab[a + t * N] = ltc.M;
            // what a lobe that lies in the plane of the view has nothing in
            tab[a + t * N].m[0][1] = 0.0;
            tab[a + t * N].m[1][0] = 0.0;
            tab[a + t * N].m[2][1] = 0.0;
            tab[a + t * N].m[1][2] = 0.0;
            mag[a + t * N] = ltc.magnitude;
            fres[a + t * N] = ltc.fresnel;
        }
        fprintf(stderr, "roughness %d of %d\r", N - a, N);
    }
    fprintf(stderr, "\n");
    static float out[N * N * 8];
    for (int t = 0; t < N; t++) {
        for (int a = 0; a < N; a++) {
            m3 inv = inverse(&tab[a + t * N]);
            double middle = inv.m[1][1];
            float *o = &out[(a + t * N) * 8];
            // as a shader builds it: columns (x, 0, y), (0, 1, 0), (z, 0, w)
            o[0] = (float)(inv.m[0][0] / middle);
            o[1] = (float)(inv.m[2][0] / middle);
            o[2] = (float)(inv.m[0][2] / middle);
            o[3] = (float)(inv.m[2][2] / middle);
            o[4] = (float)mag[a + t * N];
            o[5] = (float)fres[a + t * N];
            o[6] = 0.0f;
            o[7] = (float)sphere_over_horizon(2.0 * a / (N - 1) - 1.0, (double)t / (N - 1));
        }
    }
    FILE *file = fopen(argv[1], "wb");
    if (!file) {
        fprintf(stderr, "cannot write %s\n", argv[1]);
        return 1;
    }
    fwrite(out, sizeof(float), N * N * 8, file);
    fclose(file);
    return 0;
}
