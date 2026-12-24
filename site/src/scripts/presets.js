// The presets of the app, read from its code, and how hard each one resists
// at each of the ten places of the trigger's way, from 0 to 8.
function curva(modo, p) {
  const entre = (de, ate, forca) => Array.from({ length: 10 }, (_, i) => (i >= de && i <= ate ? forca(i) : 0));
  switch (modo) {
    case 'off': return [entre(10, 0), 0];
    case 'feedback': return [entre(p[0], 9, () => p[1]), 0];
    case 'weapon': return [entre(p[0], p[1], () => p[2]), 0];
    case 'bow': return [entre(p[0], p[1], (i) => Math.round((p[2] * (i - p[0] + 1) * 10) / (p[1] - p[0] + 1)) / 10), 0];
    case 'machine': return [entre(p[0], p[1], () => Math.max(p[2], p[3])), p[4]];
    case 'vibration': return [entre(p[0], 9, () => p[1]), p[2]];
    case 'galloping': return [entre(p[0], p[1], () => 4), p[4]]; // has no strength of its own: drawn half way
    default: throw new Error(`presets.rs tem um modo novo: ${modo}`);
  }
}

export function lerPresets(rust) {
  const achados = [...rust.matchAll(/Preset \{ id: "([^"]+)", label: "([^"]+)", mode: "([^"]+)", params: &\[([^\]]*)\],\s*description: "([^"]+)"/g)];
  if (achados.length !== rust.split('Preset { id:').length - 1) throw new Error('um preset de presets.rs não foi entendido');
  return achados.map(([, id, nome, modo, params, sobre]) => {
    const [forca, batidas] = curva(modo, params.split(',').filter((n) => n.trim()).map(Number));
    return { id, nome, sobre, forca, batidas };
  });
}
