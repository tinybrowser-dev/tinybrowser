export const __tbReadableData = host.slots('tinybrowser.readablestream.data');
// https://webidl.spec.whatwg.org/#implements
export const __tbIsReadableStream = value => __tbReadableData.has(value);
