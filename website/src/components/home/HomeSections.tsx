import { HeadingSweep } from './HeadingSweep';
import { SectionSweep } from './SectionSweep';
import { HOME_SECTIONS } from './sections';

export function HomeSections() {
  return (
    <>
      <HeadingSweep />
      <SectionSweep />
      {HOME_SECTIONS.map(({ id, Component }) => (
        <Component key={id} />
      ))}
    </>
  );
}
