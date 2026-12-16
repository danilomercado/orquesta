import { Component, type ReactNode } from "react";

/**
 * Si el diff falla (el chunk perezoso no carga o Monaco tira al renderizar), solo cae el
 * panel del diff: sin esto React desmonta toda la App, terminales incluidas. Tiene que ser
 * una clase: los error boundaries solo existen como `getDerivedStateFromError` y
 * `componentDidCatch`, que los hooks y las funciones no tienen. Se resetea de dos maneras:
 * cambiando su `key` (otro archivo) o cambiando `resetKey` (llegaron versiones nuevas del
 * mismo archivo). `resetKey` solo levanta un fallo: con el diff sano, el hijo no se desmonta,
 * así que Monaco no parpadea ni pierde el scroll en cada refresco.
 */
interface Props {
  children: ReactNode;
  resetKey: number;
}
interface State {
  fallo: boolean;
  resetKey: number;
}

export class DiffBoundary extends Component<Props, State> {
  state = { fallo: false, resetKey: this.props.resetKey };

  static getDerivedStateFromProps(props: Props, state: State): Partial<State> | null {
    return props.resetKey === state.resetKey ? null : { fallo: false, resetKey: props.resetKey };
  }

  static getDerivedStateFromError() {
    return { fallo: true };
  }

  render() {
    if (this.state.fallo) return <p className="diff-note">No se pudo mostrar el diff.</p>;
    return this.props.children;
  }
}
