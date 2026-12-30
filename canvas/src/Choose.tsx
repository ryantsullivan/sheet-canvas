import type { ComponentProps } from 'react';

const isOpen = (select: HTMLSelectElement) =>
  CSS.supports('selector(:open)') && select.matches(':open');

/**
 * The shared `Select` for a field that has its label over it. The page draws its list, so the keys come
 * by here while that is open, and Escape must not close the panel around it too.
 */
export function Choose(props: Omit<ComponentProps<'select'>, 'className' | 'onKeyDown'>) {
  return (
    <select
      {...props}
      className="dc-field sc-rule-field"
      onKeyDown={(e) => isOpen(e.currentTarget) && e.stopPropagation()}
    />
  );
}
