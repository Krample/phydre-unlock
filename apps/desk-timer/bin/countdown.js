// The timer itself, without anything to look at. Times are in milliseconds and
// come from the caller, so a paused or sleeping app does not lose time.
export const MINUTE = 60000;
const LONGEST = 600 * MINUTE;

export class Countdown {
  constructor () {
    this.reset();
  }

  reset () {
    this.total = 0;      // what was set
    this.rest = 0;       // left at the last pause
    this.since = null;   // when it was started, or null while paused
  }

  left (now) {
    return this.since === null ? this.rest : Math.max(0, this.rest - (now - this.since));
  }

  add (minutes, now) {
    if (this.over(now)) this.reset();
    const more = Math.min(minutes * MINUTE, LONGEST - this.left(now));
    this.rest = this.left(now) + more;
    this.total = Math.max(this.total + more, this.rest);
    if (this.since !== null) this.since = now;
  }

  get running () {
    return this.since !== null;
  }

  over (now) {
    return this.since !== null && this.left(now) === 0;
  }

  /** Start or pause. */
  toggle (now) {
    if (this.over(now)) { this.reset(); return; }
    if (this.since !== null) { this.rest = this.left(now); this.since = null; } else if (this.rest > 0) this.since = now;
  }

  /** 1 when just set, 0 at the end. */
  share (now) {
    return this.total ? this.left(now) / this.total : 0;
  }
}

const two = (n) => String(n).padStart(2, '0');

/** 4:59 or 1:04:59. Counts the running second as a full one, like a kitchen timer. */
export function clock (ms) {
  const s = Math.ceil(ms / 1000);
  const h = Math.floor(s / 3600);
  const m = Math.floor(s / 60) % 60;
  return h ? h + ':' + two(m) + ':' + two(s % 60) : m + ':' + two(s % 60);
}
