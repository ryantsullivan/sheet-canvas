import { useState } from 'react';
import { createRoot } from 'react-dom/client';
import '../src/styles/index.css';
import { Button, Menu, MenuItem } from '../src';

/** For the tests: the gallery holds its own menu open, and this one opens and closes. */
function Page() {
  const [chosen, setChosen] = useState(0);
  const [pressed, setPressed] = useState(0);
  return (
    <>
      <Menu label="File" align="start" trigger={<Button>File</Button>}>
        <MenuItem onSelect={() => setChosen((n) => n + 1)}>Save</MenuItem>
        <MenuItem onSelect={() => setChosen((n) => n + 1)}>Close</MenuItem>
      </Menu>
      <Button onClick={() => setPressed((n) => n + 1)}>Pressed {pressed}</Button>
      <p role="status">Chosen {chosen}</p>
    </>
  );
}

createRoot(document.getElementById('root')!).render(<Page />);
