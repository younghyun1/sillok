/** Bounded FIFO for the single writer. HTTP and timers run outside its critical section. */
export class Serial {
  #tail = Promise.resolve();
  #size = 0;
  #limit: number;

  constructor(limit: number) {
    this.#limit = limit;
  }

  run<T>(action: () => Promise<T>): Promise<T> {
    if (this.#size >= this.#limit) return Promise.reject(new Error("busy"));
    ++this.#size;
    const next = this.#tail.then(action);
    this.#tail = next.then(() => { --this.#size; }, () => { --this.#size; });
    return next;
  }
}
