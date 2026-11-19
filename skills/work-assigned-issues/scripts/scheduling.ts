/**
 * The two scheduling primitives the batch driver needs.
 *
 * Kept here so the skill depends on nothing outside its own directory and
 * works from whichever repo it is invoked in.
 */

interface Slot {
  release(): void;
}

/**
 * A counting semaphore of N slots. A freed permit is handed straight to the
 * longest-waiting caller instead of going back through the counter, so
 * acquisition order is FIFO.
 */
export class SlotPool {
  private free: number;
  private waiters: Array<(slot: Slot) => void> = [];

  constructor(size: number) {
    this.free = size;
  }

  acquire(): Promise<Slot> {
    if (this.free > 0) {
      this.free--;
      return Promise.resolve(this.mint());
    }
    return new Promise<Slot>((resolve) => this.waiters.push(resolve));
  }

  private mint(): Slot {
    let spent = false;
    return {
      release: () => {
        // Releasing twice must not conjure a permit.
        if (spent) return;
        spent = true;
        const next = this.waiters.shift();
        if (next) next(this.mint());
        else this.free++;
      },
    };
  }
}

/**
 * Milliseconds still owed before a terminal-looking status may be believed.
 * Zero once the child has been seen working, or once the floor has elapsed.
 * The deadline is absolute, so a flapping status cannot re-arm it.
 */
export function startupGrace(
  child: { startedAt: number; sawWorking: boolean },
  now: number,
  minRunSecs: number
): number {
  if (child.sawWorking) return 0;
  return Math.max(0, (child.startedAt + minRunSecs) * 1000 - now);
}
