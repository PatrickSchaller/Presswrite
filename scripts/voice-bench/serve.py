import argparse
import array
import io
import json
import os
import subprocess
import tempfile
import time
import wave
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path

import sherpa_onnx


SITE = Path(__file__).resolve().parent
ROOT = SITE.parent.parent
CACHE = ROOT / '.build' / 'voice-bench'
RATE = 16000
MAX_FRAMES = RATE * 40


def read_samples(wav):
    with wave.open(io.BytesIO(wav), 'rb') as file:
        if (file.getnchannels(), file.getsampwidth(), file.getframerate()) != (1, 2, RATE):
            raise ValueError('Expected 16-bit, 16 kHz mono PCM.')
        if not 0 < file.getnframes() <= MAX_FRAMES:
            raise ValueError('Record a clip between 0 and 40 seconds.')
        pcm = array.array('h', file.readframes(file.getnframes()))
        if len(pcm) != file.getnframes():
            raise ValueError('Audio file is incomplete.')
    return [sample / 32768 for sample in pcm]


class Recognizers:
    def __init__(self):
        model = CACHE / 'parakeet'
        self.parakeet = sherpa_onnx.OfflineRecognizer.from_transducer(
            encoder=str(model / 'encoder.int8.onnx'), decoder=str(model / 'decoder.int8.onnx'),
            joiner=str(model / 'joiner.int8.onnx'), tokens=str(model / 'tokens.txt'),
            model_type='nemo_transducer', modeling_unit='bpe', sample_rate=RATE,
            num_threads=min(8, max(1, (os.cpu_count() or 2) - 1)), provider='cpu', debug=False,
        )
        deps = ROOT / '.build' / 'deps'
        self.whisper = subprocess.Popen(
            [str(CACHE / 'whisper-bench'), str(deps / 'base.en.bin'), str(deps / 'small.en.bin')],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
            text=True, encoding='utf-8', bufsize=1,
        )
        if self.whisper.stdout.readline().strip() != 'ready':
            self.close()
            raise RuntimeError('Base and Small failed to load.')

    def compare(self, wav, samples):
        with tempfile.TemporaryDirectory(prefix='presswrite-voice-') as directory:
            path = Path(directory) / 'clip.wav'
            path.write_bytes(wav)
            self.whisper.stdin.write(f'{path}\n')
            self.whisper.stdin.flush()
            results = []
            for line in self.whisper.stdout:
                result = json.loads(line)
                if result.get('done'):
                    break
                if 'error' in result:
                    raise RuntimeError('Whisper could not read that recording.')
                results.append(result)
            else:
                raise RuntimeError('The Whisper worker stopped.')
        start = time.perf_counter()
        stream = self.parakeet.create_stream()
        stream.accept_waveform(RATE, samples)
        self.parakeet.decode_stream(stream)
        results.append({'model': 'parakeet', 'text': stream.result.text.strip(),
                        'ms': (time.perf_counter() - start) * 1000})
        return {'seconds': len(samples) / RATE, 'results': results}

    def close(self):
        self.whisper.stdin.close()
        self.whisper.wait()


class Handler(BaseHTTPRequestHandler):
    def respond(self, status, kind, body):
        self.send_response(status)
        self.send_header('Content-Type', kind)
        self.send_header('Content-Length', str(len(body)))
        self.send_header('Cache-Control', 'no-store')
        self.send_header('Content-Security-Policy', "default-src 'self'; style-src 'unsafe-inline'; object-src 'none'; frame-ancestors 'none'")
        self.end_headers()
        self.wfile.write(body)

    def send_json(self, status, payload):
        self.respond(status, 'application/json', json.dumps(payload).encode('utf-8'))

    def do_GET(self):
        assets = {'/': ('index.html', 'text/html; charset=utf-8'),
                  '/compare.js': ('compare.js', 'text/javascript; charset=utf-8'),
                  '/capture.js': ('capture.js', 'text/javascript; charset=utf-8'),
                  '/paste-test': ('paste-test.html', 'text/html; charset=utf-8')}
        if self.path in assets:
            filename, kind = assets[self.path]
            self.respond(200, kind, (SITE / filename).read_bytes())
        else:
            self.send_error(404)

    def do_POST(self):
        origin = f'http://127.0.0.1:{self.server.server_port}'
        if self.path != '/compare' or self.headers.get('Origin') != origin:
            self.send_error(403)
            return
        try:
            length = int(self.headers.get('Content-Length', '0'))
            if self.headers.get_content_type() != 'audio/wav' or not 44 < length <= MAX_FRAMES * 2 + 128:
                raise ValueError('Use a WAV at most 40 seconds long.')
            wav = self.rfile.read(length)
            samples = read_samples(wav)
        except (ValueError, EOFError, wave.Error) as error:
            self.send_json(400, {'error': str(error)})
            return
        try:
            result = self.server.recognizers.compare(wav, samples)
        except (OSError, RuntimeError) as error:
            self.send_json(500, {'error': str(error)})
            return
        self.send_json(200, result)

    def log_message(self, *_):
        pass


def main():
    args = argparse.ArgumentParser(description='Run the local Presswrite voice comparison.')
    args.add_argument('--port', type=int, default=8765)
    args = args.parse_args()
    with HTTPServer(('127.0.0.1', args.port), Handler) as server:
        print('Loading Base, Small, and Parakeet…', flush=True)
        server.recognizers = Recognizers()
        print(f'Voice comparison ready at http://127.0.0.1:{args.port}/', flush=True)
        try:
            server.serve_forever()
        except KeyboardInterrupt:
            pass
        finally:
            server.recognizers.close()


if __name__ == '__main__':
    main()
