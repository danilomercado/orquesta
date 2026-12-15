import { Component, type ReactNode } from "react";

/**
 * Si el diff falla (el chunk perezoso no carga o Monaco tira al renderizar), solo cae el
 * panel del diff: sin esto React desmonta toda la App, terminales incluidas. Tiene que ser
 * una clase: los error boundaries solo existen como `getDerivedStateFromError` y
 * `componentDidCatch`, que los hooks y las funciones no tienen. Se resetea cambiando su `key`.
 */
export class DiffBoundary extends Component<{ children: ReactNode }, { fallo: boolean }> {
  state = { fallo: false };

  static getDerivedStateFromError() {
    return { fallo: true };
  }

  render() {
    if (this.state.fallo) return <p className="diff-note">No se pudo mostrar el diff.</p>;
    return this.props.children;
  }
}
