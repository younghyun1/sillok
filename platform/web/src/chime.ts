import type { Prompt } from "./messages.ts";

/** The foreground list is bounded to four handles. A refresh or tab switch must not replay it. */
export function newReminder(previous: ReadonlySet<string>, alerts: readonly Prompt[]): boolean {
  return alerts.some(alert => !previous.has(alert.handle));
}

/** A single soft notification tone. Release the audio device between reminders. */
export function chime(): void {
  if (!window.AudioContext || document.hidden) return;
  let context: AudioContext | undefined;
  try {
    const audio = context = new AudioContext();
    if (audio.state !== "running") {
      void audio.close().catch(() => {});
      return;
    }
    const tone = audio.createOscillator();
    const volume = audio.createGain();
    const at = audio.currentTime;
    tone.frequency.value = 740;
    volume.gain.setValueAtTime(0, at);
    volume.gain.linearRampToValueAtTime(0.12, at + 0.015);
    volume.gain.exponentialRampToValueAtTime(0.0001, at + 0.36);
    tone.connect(volume).connect(audio.destination);
    tone.onended = () => { void audio.close().catch(() => {}); };
    tone.start(at);
    tone.stop(at + 0.37);
  } catch {
    // A blocked audio device must not interrupt delivery or actions.
    void context?.close().catch(() => {});
  }
}
