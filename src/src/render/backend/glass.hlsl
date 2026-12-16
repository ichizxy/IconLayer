// Packed premultiplied BGRA. Match raster::mix and raster::over exactly;
// hardware bilinear filtering rounds at different phases.
Buffer<uint> src : register(t0);
RWBuffer<uint> result : register(u0);

uint4 unpackColor(uint p) {
    return (p >> uint4(0, 8, 16, 24)) & 255u;
}

uint4 blend(uint4 a, uint4 b, uint t) {
    return (a * (256u - t) + b * t + 128u) >> 8;
}

uint4 over(uint4 dst, uint4 color) {
    uint4 v = dst * (255u - color.w) + 128u;
    return color + ((v + (v >> 8)) >> 8);
}

// Header, row colors, optional 24.8 texture coordinates and cropped light
// plane, sharp artwork, then previous layers only for nonuniform targets.
[numthreads(16, 16, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    uint w = src[0], h = src[1], stride = src[2];
    if (id.x >= w || id.y >= h) return;
    uint i = id.y * w + id.x;
    uint p = src[5] + i;
    uint prev = src[6] ? src[p + w * h] : src[3];
    uint4 dst = unpackColor(prev);
    if (stride) {
        uint x = src[7 + h + id.x], y = src[7 + w + h + id.y];
        uint a = 7 + w + h * 2 + (y >> 8) * stride + (x >> 8);
        uint b = a + ((y & 255) ? stride : 0);
        uint dx = (x & 255) ? 1 : 0;
        uint4 lo = blend(unpackColor(src[a]), unpackColor(src[b]), y & 255);
        uint4 hi = blend(unpackColor(src[a + dx]), unpackColor(src[b + dx]), y & 255);
        uint4 light = blend(lo, hi, x & 255);
        if (prev != src[3]) light = over(light, dst);
        dst = blend(dst, light, src[4]);
    }
    uint4 tint = unpackColor(src[7 + id.y]);
    uint4 c = over(dst, over(tint, unpackColor(src[p])));
    result[i] = c.x | (c.y << 8) | (c.z << 16) | (c.w << 24);
}
