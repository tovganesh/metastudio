MeTA Studio is programmable IDE tailored for a computational chemist.

**Two versions are in this repository:**

  * `metastudio/` is the Java version described in the [2009 paper](https://doi.org/10.1002/jcc.21088). It is kept permanently as the historical version. The rest of this page is about it.
  * [`rust/`](rust/README.md) is the current version, rewritten from the ground up.

(This project was orginally hosted at: https://code.google.com/p/metastudio/, has moved to GitHub as Google Code is closing down.)

Main features include:

  * A programmable interface primarily through BeanShell with support for  [other languages](https://github.com/tovganesh/metastudio/blob/wiki/ProjectHome.md)
  * Workspace support
  * Visualization and Rendering (through JRman)
  * Support for 3-D scalar field visualization
  * Access to embedded Jmol and its libraries
  * Access to parts or modifications of quantumj and mathutils libraries (hosted on java.net) for Quantum Chemical calculations
  * Support for Divide and Conquer type algorithms for large scale Quantum Chemical calculations
  * A peer-to-peer networking interface for grouping instances of MeTA studio running on multiple machines to perform varied tasks including computation, rendering and collaboration

To be included:

  * A new Mathematica type interface tailored for computational chemistry
  * A collaborative environment for interaction among computational chemists working on similar problems


Ahead in future:

  * MeTA Studio is not meant to be restricted for use in Computational Chemistry domain, although currently it is more focused towards it. I expect many frameworks in MeTA Studio to expand on to other computational science(s) in near future, with hopefully strong contributions from experts in other fields.
  * I envisage MeTA Studio to be a complete platform for doing computational science, whether it be as a tool, as a programming platform for building new scientific applications, or even as a teaching aid.


Installation and other information:

  * For installation instructions check https://github.com/tovganesh/metastudio/blob/wiki/Installation.md.
  * Also check https://github.com/tovganesh/metastudio/tree/wiki for general help articles on various topics related to MeTA Studio.
  * For latest updates and screen shots check out my blog at http://tovganesh.blogspot.com/search/label/MeTA

  * Latest Version: 2.0.15122014
  * Online Update Release Date (no longer supported): 14 January, 2013
  * Full Binary Release Date: 27 August, 2011
  * Daily source update (GitHub): https://github.com/tovganesh/metastudio/
  * To get involved check: [How you can help](https://github.com/tovganesh/metastudio/blob/wiki/HelpNeeded.md)
  * Due to change in policies of Google Code, I will no longer support online updates. The last available online update will be v. 2.0.14012013. Henceforth, the updates and any future downloads will be provided on the Google Drive from: https://drive.google.com/folderview?id=0B6SbW3GtHMN5blNzd3hrcHhDbGc&usp=sharing


---


**News!**
  * Gave a talk at eResearch Australasia' 09. Have got some pretty interesting feedback here, will be blogging more about these in coming days, which may have quite an impact in the direction that MeTA Studio will head in longer time. The official page is here http://www.eresearch.edu.au/ganesh2009. The slides are here http://tovganesh.googlepages.com/metastudio.pdf.
  * Gave a lightning demo-cum-talk on Talk capabilities of MeTA Studio at OzLabs unconference'09. The (un) slides are [here](http://tovganesh.googlepages.com/meta-for-talk.pdf).
  * Happy to say that a report describing MeTA Studio is published in [J. Comput. Chem.](http://doi.wiley.com/10.1002/jcc.21088) (Volume 30, Pages 661 - 672, 2009). I hope that this brings in more developers and users for the MeTA Studio platform!


---

**License**

MeTA Studio was originally licensed under LGPL. I am now, re-licensing the whole code base of MeTA Studio under MIT license. Moving forward, the new distribution license of MeTA Studio will be MIT license (https://opensource.org/licenses/MIT).

Since the original hosting of MeTA Studio project was on Google code, which has since shut down, and has listed all its projects as "archived", I won't be able to change the licensing information there.

---

**Related**

The QM code library in MeTA Studio is probably the first attempt at writing QM code from ground up in Java. This forms the basis of the code that is currently maintained by Mark Williamson, see JQuantee (https://github.com/mjw99/jquante). 

---


**Citation**
> If you use MeTA Studio in a research publication, you may cite the following:

> "MeTA studio: A cross platform, programmable IDE for computational chemist", V. Ganesh, _J. Comput. Chem._, **30**, 661 (2009). (Web: https://github.com/tovganesh/metastudio/)


