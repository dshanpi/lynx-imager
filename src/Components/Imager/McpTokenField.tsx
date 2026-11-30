import { useState, type ReactNode } from 'react';

export function McpTokenField({
  id,
  token,
  placeholder,
  children,
}: {
  id: string;
  token: string | null;
  placeholder: string;
  children?: ReactNode;
}) {
  const [revealed, setRevealed] = useState<string | null>(null);
  const visible = !!token && revealed === token;

  return (
    <div className="mcp-credential">
      <input
        id={id}
        readOnly
        type={visible ? 'text' : 'password'}
        autoComplete="off"
        value={visible ? token : token ? '••••••••••••••••' : ''}
        placeholder={placeholder}
      />
      <button
        type="button"
        disabled={!token}
        aria-pressed={visible}
        onClick={() => setRevealed(visible ? null : token)}
      >
        {visible ? '隐藏令牌' : '显示令牌'}
      </button>
      {children}
    </div>
  );
}
