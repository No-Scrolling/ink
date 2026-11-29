const FRAME_SAMPLES = 4096;

class InkAudioInput extends AudioWorkletProcessor {
  frame = new Int16Array(FRAME_SAMPLES);
  offset = 0;

  process([input]) {
    const samples = input[0];
    if (samples) {
      for (const sample of samples) {
        this.frame[this.offset++] = Math.max(-32768, Math.min(32767, Math.round(sample * 32768)));
        if (this.offset === FRAME_SAMPLES) {
          this.port.postMessage(this.frame, [this.frame.buffer]);
          this.frame = new Int16Array(FRAME_SAMPLES);
          this.offset = 0;
        }
      }
    }
    return true;
  }
}

registerProcessor("ink-audio-input", InkAudioInput);
