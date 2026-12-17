// Opt in to DD's byte-string hook. Keep apply lists below the argument
// limit and use a view for each chunk instead of pushing individual bytes.
globalThis.__dd_typed.latin1 = function latin1(buffer, offset, length) {
  let text = "";
  for (let i = 0; i < length; i += 4096) {
    const bytes = new Uint8Array(buffer, offset + i, Math.min(4096, length - i));
    text += String.fromCharCode.apply(null, bytes);
  }
  return text;
};
