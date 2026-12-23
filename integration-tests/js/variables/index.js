export let count = 0;
export const fixed = 4;
export function bump() {
  count++;
}
export const config = { depth: 1 };
export function configDepth() {
  return config.depth;
}
