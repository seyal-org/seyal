import { HOME_SECTIONS } from './sections';

export function HomeSections() {
  return (
    <>
      {HOME_SECTIONS.map(({ id, Component }) => (
        <Component key={id} />
      ))}
    </>
  );
}
