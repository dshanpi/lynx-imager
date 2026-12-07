// Keep the stored port name as the IPC/MCP key when displaying older automatic names.
export function stationPortLabel(name: string) {
  return name.replace(/^USB 端口 /, '烧录端口 ');
}
