export const defaultMcpPort = '8766';

export function mcpPortText(endpoint: string | null, fallback: string) {
  return endpoint ? new URL(endpoint).port || '80' : fallback;
}

export function mcpPortNumber(text: string) {
  const port = Number(text);
  return Number.isInteger(port) && port >= 1 && port <= 65535 ? port : null;
}

export function mcpConnectionText(address: string, token: string) {
  return `URL: ${address}\nAuthorization: Bearer ${token}`;
}
