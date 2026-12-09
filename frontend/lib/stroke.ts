/** Freehand-stroke geometry helpers (image-pixel space, integer coords). */

export type Point = [number, number];

/**
 * Expand a stroke centerline into a closed width-aware polygon outline
 * (left offsets forward + right offsets reversed, with round caps).
 *
 * This is what makes brush size real end-to-end: the cleaner builds its
 * inpaint mask by filling the stored polygon, so a wider polygon erases a
 * wider area — no backend change needed.
 *
 * The outline is only as good as the point spacing: offsets from sparse
 * samples don't connect (visible gaps along the stroke, overlaps where the
 * direction turns, and a coarse octagon look). The centerline is therefore
 * resampled by arc length at ~r/2 spacing before offsetting, and the caps
 * are built from the side endpoints' own angles so no seam can open.
 */
export function strokeToPolygon(points: Point[], width: number): Point[] {
  const r = Math.max(1, Math.round(width / 2));
  const n = points.length;
  if (n === 0) return [];
  if (n === 1) {
    const [x, y] = points[0];
    return [
      [x - r, y - r], [x + r, y - r], [x + r, y + r], [x - r, y + r],
    ];
  }

  // Arc-length resampling: emit a sample every `step` px along the line.
  const resample = (src: Point[], step: number): Point[] => {
    const out: Point[] = [src[0]];
    let carry = 0;
    for (let i = 1; i < src.length; i++) {
      const [ax, ay] = src[i - 1];
      const [bx, by] = src[i];
      const segLen = Math.hypot(bx - ax, by - ay);
      if (segLen === 0) continue;
      const ux = (bx - ax) / segLen;
      const uy = (by - ay) / segLen;
      let d = carry;
      while (d + step <= segLen) {
        d += step;
        out.push([ax + ux * d, ay + uy * d]);
      }
      carry = d - segLen; // negative: distance already covered into this segment
      // last segment's remainder is the next carry
      if (i === src.length - 1) out.push([bx, by]);
    }
    return out;
  };

  // ~2 samples per radius keeps adjacent offsets connected; fewer points on
  // wide brushes. The outline carries 2 points per sample plus caps and the
  // backend accepts 2000-point polygons — cap the sample count at 900.
  let totalLen = 0;
  for (let i = 1; i < n; i++) {
    totalLen += Math.hypot(points[i][0] - points[i - 1][0],
                           points[i][1] - points[i - 1][1]);
  }
  const step = Math.max(2, Math.ceil(r / 2));
  let pts = resample(points, step);
  if (pts.length > 900) {
    pts = resample(points, Math.max(step, Math.ceil(totalLen / 900)));
  }

  const m = pts.length;
  const left: Point[] = [];
  const right: Point[] = [];
  for (let i = 0; i < m; i++) {
    const p = pts[i];
    const a = pts[Math.max(0, i - 1)];
    const b = pts[Math.min(m - 1, i + 1)];
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    const len = Math.hypot(dx, dy);
    if (len === 0) {
      dx = 1;
      dy = 0;
    } else {
      dx /= len;
      dy /= len;
    }
    // Perpendicular (-dy, dx), rounded to integer pixels.
    left.push([Math.round(p[0] - dy * r), Math.round(p[1] + dx * r)]);
    right.push([Math.round(p[0] + dy * r), Math.round(p[1] - dx * r)]);
  }

  // Round caps: arc around the end center from one side's exact angle to the
  // other's, so the cap meets the sides with no seam. 8 steps keeps a cap
  // visually round at mask resolution.
  const norm = (nrm: Point): number => Math.atan2(nrm[1], nrm[0]);
  const angDiff = (a: number, b: number): number => {
    let d = b - a;
    while (d > Math.PI) d -= 2 * Math.PI;
    while (d < -Math.PI) d += 2 * Math.PI;
    return d;
  };
  const cap = (c: Point, fromAngle: number, toAngle: number): Point[] => {
    const steps = 8;
    const pts2: Point[] = [];
    for (let s = 1; s < steps; s++) {
      const ang = fromAngle + ((toAngle - fromAngle) * s) / steps;
      pts2.push([Math.round(c[0] + Math.cos(ang) * r),
                 Math.round(c[1] + Math.sin(ang) * r)]);
    }
    return pts2;
  };
  // left[i] sits at angle aN(i) from pts[i]. The end cap sweeps from the left
  // endpoint to the right endpoint (aN ± π) through the stroke's FORWARD
  // direction; the start cap sweeps from the right endpoint back to the left
  // one through the BACKWARD direction. `pick` chooses the semicircle whose
  // midpoint is nearest the wanted direction.
  const aN0 = norm([left[0][0] - pts[0][0], left[0][1] - pts[0][1]]);
  const aNEnd = norm([left[m - 1][0] - pts[m - 1][0],
                      left[m - 1][1] - pts[m - 1][1]]);
  const endDir = Math.atan2(pts[m - 1][1] - pts[m - 2][1],
                            pts[m - 1][0] - pts[m - 2][0]);
  const startDir = Math.atan2(pts[1][1] - pts[0][1], pts[1][0] - pts[0][0]);
  const pick = (a: number, via: number): number => {
    const d1 = Math.abs(angDiff(a + Math.PI / 2, via));
    const d2 = Math.abs(angDiff(a - Math.PI / 2, via));
    return d1 <= d2 ? a + Math.PI : a - Math.PI;
  };
  const endTo = pick(aNEnd, endDir); // right endpoint of the end cap
  const aR0 = pick(aN0, startDir + Math.PI); // right endpoint of the start cap

  return [
    ...left,
    ...cap(pts[m - 1], aNEnd, endTo),
    ...[...right].reverse(),
    ...cap(pts[0], aR0, aN0),
  ];
}

/**
 * Stride-downsample a point list to at most `max` points, always keeping
 * the first and last points so the stroke keeps its endpoints.
 */
export function downsamplePoints(points: Point[], max: number): Point[] {
  if (points.length <= max) return points;
  const stride = Math.ceil(points.length / max);
  const out = points.filter((_, i) => i % stride === 0);
  const last = points[points.length - 1];
  const tail = out[out.length - 1];
  if (tail[0] !== last[0] || tail[1] !== last[1]) out.push(last);
  return out.slice(0, max);
}

/**
 * Light freehand smoothing: replace each interior point with the mean of a
 * small symmetric window, endpoints pinned. A couple of passes removes the
 * hand tremor / pointer jitter that makes strokes look jagged, both in the
 * live preview and in the committed polygon (whose outline is exactly what
 * the cleaner erases).
 */
export function smoothPoints(
  points: Point[],
  passes = 2,
  window = 3,
): Point[] {
  if (points.length < 5 || passes <= 0) return points;
  let pts = points;
  for (let pass = 0; pass < passes; pass++) {
    const out: Point[] = [pts[0]];
    for (let i = 1; i < pts.length - 1; i++) {
      let sx = 0;
      let sy = 0;
      let n = 0;
      for (let k = -window; k <= window; k++) {
        const q = pts[Math.min(pts.length - 1, Math.max(0, i + k))];
        sx += q[0];
        sy += q[1];
        n++;
      }
      out.push([Math.round(sx / n), Math.round(sy / n)]);
    }
    const last = pts[pts.length - 1];
    out.push(last);
    pts = out;
  }
  return pts;
}
