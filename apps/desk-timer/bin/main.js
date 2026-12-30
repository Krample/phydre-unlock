// Desk Timer: a countdown that floats next to your work.
// Uses the calls that our test app has shown to work on the headset; everything
// else is optional and may fail without taking the timer with it.
import { LandscapeApp, ui } from 'lumin';
import { Countdown, clock } from './countdown.js';

const { UiText, UiButton, EclipseLabelType, Alignment, HorizontalTextAlignment } = ui;
// All in metres. Every text gets a size of its own: the label styles are far larger than
// their names suggest (kT7 is 0.058), and the first version drew over its own dial.
const DIAL = 0.07;
const BUTTON = { width: 0.105, height: 0.045, text: 0.02, apart: 0.117, y: -0.085 };
const RIGHT = 0.085;             // middle of the time and of the line below it
const MARKS = 60;

function optional (what, call) {
  try { return call(); } catch (e) { print('[timer] ' + what + ': ' + e); return null; }
}

class DeskTimer extends LandscapeApp {
  init () { return 0; }

  onAppStart () {
    this.timer = new Countdown();
    this.shown = new Map();
    const prism = this.requestNewPrism([0.5, 0.28, 0.1]);
    const root = prism.getRootNode();

    this.time = this.label(prism, root, 'Desk Timer', EclipseLabelType.kT2, 0.05, [RIGHT, 0.075, 0]);
    this.hint = this.label(prism, root, ' ', EclipseLabelType.kB2, 0.022, [RIGHT, 0.02, 0]);
    optional('colour', () => this.hint.setTextColor([0.72, 0.8, 0.88, 1]));

    this.button(prism, root, '+1 min', 0, (now) => this.timer.add(1, now));
    this.button(prism, root, '+5 min', 1, (now) => this.timer.add(5, now));
    this.go = this.button(prism, root, 'Start', 2, (now) => this.timer.toggle(now));
    this.button(prism, root, 'Reset', 3, () => this.timer.reset());

    this.hand = optional('dial', () => this.dial(prism, root, [-0.15, 0.055, 0]));
    this.refresh();
  }

  label (prism, root, text, type, size, place) {
    const l = UiText.CreateEclipseLabel(prism, text, type);
    l.setTextSize(size);
    l.setAlignment(Alignment.CENTER_CENTER);
    l.setTextAlignment(HorizontalTextAlignment.kCenter);
    l.setLocalPosition(place);
    root.addChild(l);
    return l;
  }

  /** All equally wide, so that they stay apart whatever is written on them. */
  button (prism, root, text, column, press) {
    const b = UiButton.Create(prism, text, BUTTON.width, BUTTON.height);
    optional('button text', () => b.setTextSize(BUTTON.text));
    b.setLocalPosition([(column - 1.5) * BUTTON.apart, BUTTON.y, 0]);
    b.onActivateSub(() => { press(Date.now()); this.refresh(); });
    root.addChild(b);
    return b;
  }

  /** A ring of 60 marks and a hand that starts at the top. */
  dial (prism, root, place) {
    const ring = prism.createLineNode();
    for (let i = 0; i < MARKS; i++) {
      const a = i / MARKS * 2 * Math.PI;
      for (const r of [DIAL, DIAL - (i % 5 ? 0.005 : 0.012)]) ring.addPoints([Math.sin(a) * r, Math.cos(a) * r, 0]);
      ring.addLineBreak();
    }
    ring.setLocalPosition(place);
    root.addChild(ring);
    const hand = prism.createLineNode();
    hand.addPoints([0, 0, 0]);
    hand.addPoints([0, DIAL - 0.015, 0]);
    hand.setLocalPosition(place);
    root.addChild(hand);
    return hand;
  }

  /** Sets a text only when it changed. */
  write (node, text) {
    if (this.shown.get(node) === text) return;
    this.shown.set(node, text);
    node.setText(text);
  }

  refresh () {
    const now = Date.now();
    const t = this.timer;
    const over = t.over(now);
    const blink = over && Math.floor(now / 500) % 2;
    this.write(this.time, over ? (blink ? ' ' : 'Time is up') : clock(t.left(now)));
    this.write(this.hint, over ? 'press OK' : t.running ? 'of ' + clock(t.total) : t.total ? 'paused' : 'add minutes, then Start');
    this.write(this.go, over ? 'OK' : t.running ? 'Pause' : 'Start');
    if (this.hand) {
      const half = -Math.PI * t.share(now);
      this.hand.setLocalRotation([0, 0, Math.sin(half), Math.cos(half)]);
    }
  }

  updateLoop () {
    this.refresh();
    return true;
  }
}

// Longest wait between two updateLoop calls, in seconds.
export default new DeskTimer(0.1);
