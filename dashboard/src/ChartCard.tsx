import { useState } from 'react';
import { CommandDropdown, IconButton } from '@canvas/design';
import {
  ChartColumn,
  Copy,
  CopyPlus,
  MoreHorizontal,
  PencilLine,
  Table,
  Trash2,
} from '@canvas/design/icons';
import { copyChoice, textAt } from './boardMenu';
import { ChartView } from './ChartView';
import type { ChartSource } from './model';
import { askChoices } from './Tile';
import { PointMenu, copy, entriesOf, type Choices } from './PointMenu';
import { useTheme } from './theme';

export interface ChartCardProps {
  source: ChartSource;
  /** Drawn again whenever this changes. */
  version: number;
  chart: string;
  label: string;
  /** Opens what changes it. */
  onEdit?: () => void;
  /** Starts a comment on it, or a question to Claude. */
  onComment?: (toClaude: boolean) => void;
  /** Puts it on the clipboard. */
  onCopy?: (() => void) | undefined;
  /** Puts another one beside it. */
  onDuplicate?: (() => void) | undefined;
  /** Left out, the chart cannot be removed. */
  onRemove?: () => void;
  /** Tells what happened, as that something is copied, or could not be. */
  say?: (words: string, failed: boolean) => void;
}

/** A chart by itself, with its title, such as one that floats over the cells of a sheet. */
export function ChartCard({
  label,
  onEdit,
  onComment,
  onCopy,
  onDuplicate,
  onRemove,
  say,
  ...chart
}: ChartCardProps) {
  const theme = useTheme();
  const [asTable, setAsTable] = useState(false);
  const choices: Choices = [
    [
      onEdit && { label: 'Change the chart', icon: <PencilLine size={16} />, act: onEdit },
      {
        label: asTable ? 'Show the chart' : 'Show the values',
        icon: asTable ? <ChartColumn size={16} /> : <Table size={16} />,
        act: () => setAsTable(!asTable),
      },
    ],
    [
      onCopy && { label: 'Copy', icon: <Copy size={16} />, keys: 'Mod-C', act: onCopy },
      onDuplicate && {
        label: 'Duplicate',
        icon: <CopyPlus size={16} />,
        keys: 'Mod-D',
        act: onDuplicate,
      },
    ],
    askChoices(onComment),
    [
      onRemove && {
        label: 'Remove from this sheet',
        icon: <Trash2 size={16} />,
        keys: 'Delete',
        act: onRemove,
      },
    ],
  ];
  const copyText = (text: string, name: string) =>
    void copy(text, name).then(({ words, failed }) => say?.(words, failed));
  return (
    <PointMenu
      look={textAt}
      offer={(text) => ({ label, choices: [[copyChoice(text, copyText)], ...choices] })}
    >
      <div className="sd-card">
        <CommandDropdown
          label={`${label} options`}
          trigger={
            <IconButton label={`Options for ${label}`} size="sm" className="sd-options-button">
              <MoreHorizontal size={16} />
            </IconButton>
          }
          groups={entriesOf(choices)}
        />
        <ChartView {...chart} theme={theme} label={label} asTable={asTable} titled />
      </div>
    </PointMenu>
  );
}
