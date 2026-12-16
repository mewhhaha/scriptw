import { encode, decode } from "scriptw:utf8";
globalThis.__dd_typed = {
  utf8Encode(s) {
    return encode(s).buffer;
  },
  utf8Decode(buf, offset, length) {
    return decode(new Uint8Array(buf, offset, length));
  },
};
