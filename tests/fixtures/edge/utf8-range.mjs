import { encode, decodeRange } from "scriptw:utf8";
globalThis.__dd_typed = {
  utf8Encode(s) {
    return encode(s).buffer;
  },
  utf8Decode: decodeRange,
};
