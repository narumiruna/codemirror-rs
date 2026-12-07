import setup from '../setup/driver.mjs';
export default (chrome, args, url) => setup(chrome, args, url + '#go-mounted');
