import { StdioServerTransport } from '@modelcontextprotocol/sdk/server/stdio.js';
import { serializeMessage } from '@modelcontextprotocol/sdk/shared/stdio.js';

const MAX_REQUESTS = 64;
const PAUSE_REQUESTS = 16;
const MAX_MESSAGE_BYTES = 4 * 1024 * 1024;
const MAX_PENDING_BYTES = 8 * 1024 * 1024;

/** Official MCP framing with bounded outstanding work, including schema errors. */
export class BoundedStdioTransport extends StdioServerTransport {
  constructor(input = process.stdin, output = process.stdout) {
    super(input, output, { maxBufferSize: 64 * 1024 });
    this.input = input;
    this.output = output;
    this.requests = new Set();
    this.writes = new Set();
    this.pendingBytes = 0;
    this.closed = false;
    this.outputError = () => this.fail('MCP output stream failed');
    this.outputClose = () => {
      this.output.off('error', this.outputError);
      void this.close();
    };
  }

  async start() {
    this.output.on('error', this.outputError);
    this.output.once('close', this.outputClose);
    const receive = this.onmessage;
    this.onmessage = (message, extra) => {
      if (this.closed) return;
      if (message.id !== undefined && typeof message.method === 'string') {
        if (this.requests.has(message.id) || this.requests.size >= MAX_REQUESTS) {
          this.fail('MCP outstanding-request limit or duplicate in-flight ID');
          return;
        }
        this.requests.add(message.id);
        if (this.requests.size >= PAUSE_REQUESTS) this.input.pause();
      }
      receive?.(message, extra);
    };
    await super.start();
  }

  async send(message) {
    if (this.closed) throw new Error('MCP transport is closed');
    const data = serializeMessage(message);
    const bytes = Buffer.byteLength(data);
    if (bytes > MAX_MESSAGE_BYTES || this.pendingBytes + bytes > MAX_PENDING_BYTES || this.writes.size >= MAX_REQUESTS) {
      this.fail('MCP pending-response byte or count limit');
      throw new Error('MCP response capacity exceeded');
    }
    const completion = Promise.withResolvers();
    const write = { finish: undefined };
    let finished = false;
    write.finish = error => {
      if (finished) return;
      finished = true;
      this.writes.delete(write);
      this.pendingBytes -= bytes;
      if (message.id !== undefined && message.method === undefined) this.requests.delete(message.id);
      if (error) completion.reject(error);
      else completion.resolve();
      if (!this.closed && this.requests.size < PAUSE_REQUESTS && this.pendingBytes < MAX_MESSAGE_BYTES) this.input.resume();
    };
    this.writes.add(write);
    this.pendingBytes += bytes;
    if (this.pendingBytes >= MAX_MESSAGE_BYTES) this.input.pause();
    try { this.output.write(data, error => write.finish(error)); }
    catch (error) { write.finish(error); }
    return completion.promise;
  }

  fail(message) {
    if (this.closed) return;
    // Never echo untrusted request bodies while explaining a transport shutdown.
    process.stderr.write(`sema-intelligence: SEMA_MCP_CAPACITY: ${message}; closing the connection\n`);
    void this.close();
  }

  async close() {
    if (this.closed) return;
    this.closed = true;
    const error = new Error('MCP connection closed before response delivery');
    for (const write of [...this.writes]) write.finish(error);
    this.requests.clear();
    await super.close();
    this.input.destroy();
    this.output.destroy();
  }
}
