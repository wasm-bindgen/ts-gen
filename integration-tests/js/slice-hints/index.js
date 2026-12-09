const describe = (values) =>
  `${Array.isArray(values) ? "Array" : values.constructor.name}(${Array.from(values, String).join(",")})`;

let kept;
export const keepView = (data) => {
  kept = data;
};
export const keepCopy = (data) => {
  kept = data;
};
export const keepUnsharedView = (data) => {
  kept = data;
};
export const keepSharedView = (data) => {
  kept = data;
};
export const fillView = (buf) => {
  buf.fill(7);
};
export const fillUnsharedView = (buf) => {
  buf.fill(6);
};
export const first = () => Number(kept[0]);
export const entries = describe;
export const bytes = describe;
export const listCopy = describe;
export const listView = describe;
export const digest = describe;
export const describeTarget = (target) => describe(target.buffer);
