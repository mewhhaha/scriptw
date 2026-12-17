// DevTools CPU sampling of the local test Worker. Keep profiles out of the
// HTTP timing path and allow only the loopback instance started by the driver.
const fs = require("node:fs");
const readline = require("node:readline");
const socket = new WebSocket("ws://127.0.0.1:" + Number(process.argv[2]) + "/app");
let id = 0;
async function command(method, params = {}) {
  const request = ++id;
  return new Promise((resolve, reject) => {
    socket.onmessage = ({ data }) => {
      const msg = JSON.parse(data);
      if (msg.id !== request) return;
      if (msg.error) reject(new Error(msg.error.message));
      else resolve(msg.result);
    };
    socket.send(JSON.stringify({ id: request, method, params }));
  });
}
socket.onopen = async () => {
  await command("Profiler.enable");
  await command("Profiler.setSamplingInterval", { interval: Number(process.argv[3]) });
  const commands = readline.createInterface({ input: process.stdin });
  let index = 0;
  console.log("ready");
  for await (const line of commands) {
    if (line === "start") await command("Profiler.start");
    else if (line === "stop") {
      const { profile } = await command("Profiler.stop");
      fs.writeFileSync("cpu-" + index++ + ".json", JSON.stringify(profile.nodes));
    } else throw new Error("Unknown profile command");
    console.log("ok");
  }
  socket.close();
};
socket.onerror = () => process.exit(1);
