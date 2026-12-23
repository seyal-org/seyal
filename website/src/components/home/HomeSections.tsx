import { HeadingSweep } from './HeadingSweep';
import { HOME_SECTIONS } from './sections';

export function HomeSections() {
  return (
    <>
      <HeadingSweep />
      {HOME_SECTIONS.map(({ id, Component }) => (
        <Component key={id} />
      ))}
    </>
  );
}
