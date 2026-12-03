const rate = 16000;
const maxFrames = 40 * rate;
const phrases = {
  hosting: 'Ask whether they already have any hosting options, specifically one that could host a Node server.',
  negative: 'There is no server to restart. The hosting team has not set one up yet.',
  name: 'I’m working on the TraceGains document compare tool for the QA department.',
  correction: 'Liam will review the pull request on Tuesday. Actually, make that Thursday.',
  custom: '',
};
const models = {base: 'Whisper Base', small: 'Whisper Small', parakeet: 'Parakeet TDT v2'};
const phrase = document.querySelector('#phrase');
const reference = document.querySelector('#reference');
const record = document.querySelector('#record');
const save = document.querySelector('#save');
const report = document.querySelector('#report');
const status = document.querySelector('#status');
const results = document.querySelector('#results');
let capture, clip, latest;

function download(payload, name) {
  const url = URL.createObjectURL(payload);
  const link = document.createElement('a');
  link.href = url;
  link.download = name;
  link.click();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}

function makeWav(chunks, frames) {
  const data = new ArrayBuffer(44 + frames * 2);
  const view = new DataView(data);
  const tag = (offset, text) => [...text].forEach((character, index) => view.setUint8(offset + index, character.charCodeAt(0)));
  tag(0, 'RIFF'); view.setUint32(4, data.byteLength - 8, true); tag(8, 'WAVE');
  tag(12, 'fmt '); view.setUint32(16, 16, true); view.setUint16(20, 1, true); view.setUint16(22, 1, true);
  view.setUint32(24, rate, true); view.setUint32(28, rate * 2, true);
  view.setUint16(32, 2, true); view.setUint16(34, 16, true);
  tag(36, 'data'); view.setUint32(40, frames * 2, true);
  let offset = 44;
  for (const chunk of chunks) {
    for (const value of chunk) {
      view.setInt16(offset, Math.round(Math.max(-1, Math.min(32767 / 32768, value)) * 32768), true);
      offset += 2;
    }
  }
  return new Blob([data], {type: 'audio/wav'});
}

function words(text) {
  return text.toLowerCase().replace(/[’']/g, '').match(/[\p{L}\p{N}]+/gu) || [];
}

function wordErrors(expected, actual) {
  const truth = words(expected);
  const heard = words(actual);
  let previous = Array.from({length: heard.length + 1}, (_, index) => index);
  for (const [i, word] of truth.entries()) {
    const next = [i + 1];
    for (const [j, token] of heard.entries()) {
      next.push(Math.min(next[j] + 1, previous[j + 1] + 1, previous[j] + (word === token ? 0 : 1)));
    }
    previous = next;
  }
  return truth.length ? {edits: previous[heard.length], expected: truth.length} : null;
}

async function startRecording() {
  record.disabled = true;
  status.textContent = 'Opening microphone…';
  const audio = new AudioContext({sampleRate: rate});
  let stream;
  try {
    await audio.resume();
    stream = await navigator.mediaDevices.getUserMedia({audio: {channelCount: 1, echoCancellation: false,
      noiseSuppression: false, autoGainControl: false}});
    await audio.audioWorklet.addModule('/capture.js');
    if (audio.sampleRate !== rate) throw new Error('This browser did not open a 16 kHz recorder.');
    const node = new AudioWorkletNode(audio, 'voice-capture');
    const microphone = audio.createMediaStreamSource(stream);
    const silent = audio.createGain();
    silent.gain.value = 0;
    const session = {audio, stream, node, microphone, chunks: [], frames: 0, reference: reference.value.trim()};
    capture = session;
    node.port.onmessage = ({data}) => {
      if (capture !== session) return;
      const chunk = data.subarray(0, maxFrames - session.frames);
      session.chunks.push(chunk);
      session.frames += chunk.length;
      if (session.frames === maxFrames) stopRecording();
    };
    microphone.connect(node).connect(silent).connect(audio.destination);
    results.replaceChildren();
    record.textContent = 'Stop and compare';
    status.textContent = 'Recording…';
  } catch (error) {
    stream?.getTracks().forEach(track => track.stop());
    await audio.close();
    status.textContent = `Couldn’t record. ${error.message}`;
  } finally {
    record.disabled = false;
  }
}

async function stopRecording() {
  const session = capture;
  if (!session) return;
  capture = null;
  record.disabled = true;
  record.textContent = 'Record';
  save.disabled = true;
  report.disabled = true;
  session.microphone.disconnect();
  session.stream.getTracks().forEach(track => track.stop());
  await session.audio.close();
  if (session.frames < rate / 4) {
    status.textContent = 'That clip was too short. Try recording the full phrase.';
    record.disabled = false;
    return;
  }
  clip = makeWav(session.chunks, session.frames);
  save.disabled = false;
  status.textContent = 'Comparing the three models…';
  try {
    const response = await fetch('/compare', {method: 'POST', body: clip});
    const payload = await response.json();
    if (!response.ok) throw new Error(payload.error);
    latest = {...payload, reference: session.reference};
    for (const result of latest.results) {
      result.wordErrors = wordErrors(latest.reference, result.text);
      const card = document.createElement('article');
      card.className = 'panel';
      const heading = document.createElement('h2');
      const metric = result.wordErrors ? ` · ${result.wordErrors.edits} word errors / ${result.wordErrors.expected}` : '';
      heading.textContent = `${models[result.model]} · ${(result.ms / 1000).toFixed(2)} s${metric}`;
      const text = document.createElement('output');
      text.textContent = result.text || 'No speech recognized.';
      card.append(heading, text);
      results.append(card);
    }
    status.textContent = `Compared the same ${latest.seconds.toFixed(1)}-second clip on all three models.`;
    report.disabled = false;
  } catch (error) {
    status.textContent = `Comparison failed. ${error.message}`;
  } finally {
    record.disabled = false;
  }
}

phrase.onchange = () => { reference.value = phrases[phrase.value]; };
phrase.onchange();
record.onclick = () => capture ? stopRecording() : startRecording();
save.onclick = () => download(clip, 'presswrite-voice.wav');
report.onclick = () => download(new Blob([JSON.stringify(latest, null, 2)], {type: 'application/json'}), 'presswrite-results.json');
