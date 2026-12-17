export async function render(path) {
  if (path === "/healthz") return "ok";
  const storefront = await import("./request.mjs");
  return storefront.render(path);
}
