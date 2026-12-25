import { String, __tbArray, __tbBytesConcat, __tbBytesCopy, __tbUint8Array } from '../primordials.js';
import { __tbBlobData } from './file_data.js';

const __tbNormalizeLineEndings = value => String(value).replace(/\r\n|\r|\n/g, '\r\n');
// https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#multipart-form-data
const __tbMultipartEscape = value =>
  String(value).replace(/\r/g, '%0D').replace(/\n/g, '%0A').replace(/"/g, '%22');
const __tbMultipartBoundary = () => {
  const bytes = new __tbUint8Array(16);
  if (typeof crypto !== 'undefined' && typeof crypto.getRandomValues === 'function') {
    crypto.getRandomValues(bytes);
  } else {
    for (let index = 0; index < bytes.length; index++) bytes[index] = Math.floor(Math.random() * 256);
  }
  let boundary = '----tinybrowser';
  for (let index = 0; index < bytes.length; index++) boundary += bytes[index].toString(16).padStart(2, '0');
  return boundary;
};
// https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#multipart-form-data
export const __tbMultipartFormData = (entries, encode) => {
  const boundary = __tbMultipartBoundary();
  const type = 'multipart/form-data; boundary=' + boundary;
  const chunks = [];
  const push = text => __tbArray.push(chunks, encode(text));
  for (const entry of entries) {
    const name = __tbMultipartEscape(__tbNormalizeLineEndings(entry[0]));
    const value = entry[1];
    const stored = value !== null && typeof value === 'object'
      ? __tbBlobData.get(value)
      : undefined;
    push('--' + boundary + '\r\nContent-Disposition: form-data; name="' + name + '"');
    if (stored !== undefined) {
      const filename = __tbMultipartEscape(value.name === undefined ? 'blob' : value.name);
      push('; filename="' + filename + '"\r\nContent-Type: '
        + (value.type === '' ? 'application/octet-stream' : value.type) + '\r\n\r\n');
      __tbArray.push(chunks, __tbBytesCopy(stored.bytes));
    } else {
      push('\r\n\r\n' + __tbNormalizeLineEndings(value));
    }
    push('\r\n');
  }
  push('--' + boundary + '--\r\n');
  return { bytes: __tbBytesConcat(chunks), type };
};
