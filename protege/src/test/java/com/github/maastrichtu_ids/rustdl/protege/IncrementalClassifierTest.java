package com.github.maastrichtu_ids.rustdl.protege;

import java.io.*;
import java.nio.file.*;
import java.util.*;
import java.util.concurrent.*;
import org.junit.*;
import org.semanticweb.owlapi.apibinding.OWLManager;
import org.semanticweb.owlapi.model.*;
import org.semanticweb.owlapi.reasoner.*;
import static org.junit.Assert.*;

public class IncrementalClassifierTest {
    private final OWLDataFactory df = OWLManager.getOWLDataFactory();
    private OWLClass cls(String name) { return df.getOWLClass(IRI.create("urn:test:" + name)); }

    private RustdlReasoner create(OWLOntology o, boolean buffered, boolean enabled) {
        String old = System.getProperty("rustdl.incremental");
        try {
            System.setProperty("rustdl.incremental", Boolean.toString(enabled));
            return new RustdlReasoner(o, new SimpleConfiguration(),
                buffered ? BufferingMode.BUFFERING : BufferingMode.NON_BUFFERING);
        } finally {
            if (old == null) System.clearProperty("rustdl.incremental");
            else System.setProperty("rustdl.incremental", old);
        }
    }

    @Test public void reduction() throws Exception {
        Map<String,Set<String>> rows = new HashMap<>();
        rows.put("A", Set.of("A","B","C","D"));
        rows.put("B", Set.of("B","C","D"));
        rows.put("C", Set.of("B","C","D"));
        rows.put("D", Set.of("D"));
        rows.put("X", Set.of());
        RustdlJson.ClassifyJson h = IncrementalClassifier.hierarchy(rows, Set.of("X"));
        assertEquals(Set.of("B","C"), new HashSet<>(h.equivalent_groups.get(0)));
        assertEquals(Set.of(List.of("A","B"), List.of("A","C"), List.of("B","D"), List.of("C","D")),
            new HashSet<>(h.direct_subsumptions));
        rows.put("A", Set.of("A","B"));
        try {
            IncrementalClassifier.hierarchy(rows, Set.of("X"));
            fail("non-transitive reply");
        } catch (IOException expected) { /* reject */ }
    }

    @Test public void lifecycle() throws Exception {
        Assume.assumeNotNull(RustdlBinary.configuredOverride());
        for (boolean buffered : new boolean[]{true,false}) {
            OWLOntologyManager m = OWLManager.createOWLOntologyManager();
            OWLOntology o = m.createOntology();
            OWLClass a=cls("A"), b=cls("B"), c=cls("C");
            m.addAxiom(o,df.getOWLSubClassOfAxiom(a,b));
            OWLAxiom edge=df.getOWLSubClassOfAxiom(b,c);
            RustdlReasoner r=create(o,buffered,true);
            try {
                m.addAxiom(o,edge);
                assertEquals(!buffered, r.getSuperClasses(a,false).containsEntity(c));
                r.flush();
                assertTrue(r.getSuperClasses(a,false).containsEntity(c));
                IncrementalClassifier child=r.workerForTest();
                assertNotNull(child);
                m.removeAxiom(o,edge);
                if (buffered) assertTrue(r.getSuperClasses(a,false).containsEntity(c));
                r.flush();
                assertFalse(r.getSuperClasses(a,false).containsEntity(c));
                assertSame(child,r.workerForTest());
                child.close();
                m.addAxiom(o,edge);
                r.flush();
                assertTrue(r.getSuperClasses(a,false).containsEntity(c));
                assertNotSame(child,r.workerForTest());
                m.removeAxiom(o,edge);
                r.flush();
                assertFalse(r.getSuperClasses(a,false).containsEntity(c));
                assertNotNull(r.workerForTest());
            } finally { r.dispose(); }
        }
    }

    @Test public void importedSupportAndRecovery() throws Exception {
        Assume.assumeNotNull(RustdlBinary.configuredOverride());
        OWLOntologyManager manager = OWLManager.createOWLOntologyManager();
        OWLOntology root = manager.createOntology();
        IRI imported = IRI.create("urn:test:imported");
        OWLOntology other = manager.createOntology(imported);
        manager.applyChange(new AddImport(root, df.getOWLImportsDeclaration(imported)));
        OWLClass a = cls("A"), b = cls("B");
        OWLAxiom edge = df.getOWLSubClassOfAxiom(a,b);
        manager.addAxiom(root, edge);
        manager.addAxiom(other, edge);
        manager.addAxiom(root, df.getOWLDeclarationAxiom(a));
        RustdlReasoner live = create(root,true,true);
        try {
            assertTrue(live.getSuperClasses(a,false).containsEntity(b));
            IncrementalClassifier child = live.workerForTest();
            assertNotNull(child);
            manager.removeAxiom(root,edge);
            live.flush();
            assertTrue(live.getSuperClasses(a,false).containsEntity(b));
            manager.removeAxiom(other,edge);
            live.flush();
            assertFalse(live.getSuperClasses(a,false).containsEntity(b));
            assertSame(child,live.workerForTest());
            manager.addAxiom(root,edge);
            live.flush();
            child.cancel();
            try {
                live.isConsistent();
                fail("cancelled work must not trigger a retry");
            } catch (ReasonerInterruptedException expected) { /* discarded */ }
            assertNull(live.workerForTest());
            assertTrue(live.getSuperClasses(a,false).containsEntity(b));
            assertNotNull(live.workerForTest());
            manager.addAxiom(root,df.getOWLSubClassOfAxiom(df.getOWLThing(),df.getOWLNothing()));
            live.flush();
            assertFalse(live.isConsistent());
            assertNull(live.workerForTest());
        } finally { live.dispose(); }
    }

    @Test public void instanceAssertionLeavesAndReentersSession() throws Exception {
        Assume.assumeNotNull(RustdlBinary.configuredOverride());
        OWLOntologyManager manager = OWLManager.createOWLOntologyManager();
        OWLOntology o = manager.createOntology();
        manager.addAxiom(o, df.getOWLSubClassOfAxiom(cls("A"), cls("B")));
        OWLAxiom assertion = df.getOWLClassAssertionAxiom(cls("A"),
            df.getOWLNamedIndividual(IRI.create("urn:test:i")));
        RustdlReasoner live = create(o, true, true);
        try {
            assertTrue(live.isConsistent());
            assertNotNull(live.workerForTest());
            manager.addAxiom(o, assertion);
            live.flush();
            assertTrue(live.isConsistent());
            assertNull(live.workerForTest());
            manager.removeAxiom(o, assertion);
            live.flush();
            assertTrue(live.isConsistent());
            assertEquals(1, live.workerForTest().revision());
        } finally { live.dispose(); }
    }

    @Test public void flushAndDisposeDoNotWaitForClassification() throws Exception {
        Assume.assumeNotNull(RustdlBinary.configuredOverride());
        for (boolean disposing : new boolean[]{false, true}) {
            OWLOntologyManager manager = OWLManager.createOWLOntologyManager();
            OWLOntology o = manager.createOntology();
            OWLClass a = cls("A"), b = cls("B"), c = cls("C");
            manager.addAxiom(o, df.getOWLSubClassOfAxiom(a,b));
            RustdlReasoner live = create(o,true,true);
            ExecutorService threads = Executors.newFixedThreadPool(2);
            CountDownLatch sent = new CountDownLatch(1);
            CountDownLatch resume = new CountDownLatch(1);
            try {
                assertTrue(live.isConsistent());
                live.workerForTest().afterWriteForTest = () -> {
                    sent.countDown();
                    try { resume.await(); }
                    catch (InterruptedException ex) { Thread.currentThread().interrupt(); }
                };
                OWLAxiom edge = df.getOWLSubClassOfAxiom(b,c);
                manager.addAxiom(o, edge);
                live.flush();
                Future<Boolean> query = threads.submit(() -> live.getSuperClasses(a,false).containsEntity(c));
                assertTrue(sent.await(10, TimeUnit.SECONDS));
                threads.submit(() -> {
                    if (disposing) live.dispose();
                    else {
                        manager.removeAxiom(o,edge);
                        live.flush();
                    }
                }).get(5, TimeUnit.SECONDS);
                resume.countDown();
                if (disposing) {
                    try {
                        query.get(10, TimeUnit.SECONDS);
                        fail("disposed worker published an answer");
                    } catch (ExecutionException ex) {
                        assertTrue(ex.getCause() instanceof ReasonerInterruptedException);
                    }
                } else {
                    assertFalse(query.get(10, TimeUnit.SECONDS));
                    assertEquals(3,live.workerForTest().revision());
                }
            } finally {
                resume.countDown();
                threads.shutdownNow();
                live.dispose();
            }
        }
    }

    private void compare(RustdlReasoner live, OWLOntology o) {
        RustdlReasoner fresh = create(o,true,false);
        try {
            assertEquals(fresh.isConsistent(), live.isConsistent());
            assertEquals(fresh.getUnsatisfiableClasses().getEntities(),live.getUnsatisfiableClasses().getEntities());
            for (OWLClass c : o.getClassesInSignature()) {
                assertEquals(fresh.getEquivalentClasses(c).getEntities(),live.getEquivalentClasses(c).getEntities());
                if (fresh.isSatisfiable(c)) {
                    assertEquals(fresh.getSuperClasses(c,true).getFlattened(),live.getSuperClasses(c,true).getFlattened());
                    assertEquals(fresh.getSuperClasses(c,false).getFlattened(),live.getSuperClasses(c,false).getFlattened());
                    assertEquals(fresh.getSubClasses(c,true).getFlattened(),live.getSubClasses(c,true).getFlattened());
                }
            }
        } finally { fresh.dispose(); }
    }

    private void replay(String path, String next) throws Exception {
        OWLOntologyManager m=OWLManager.createOWLOntologyManager();
        OWLOntology o=m.loadOntologyFromOntologyDocument(new File(path));
        RustdlReasoner r=create(o,true,true);
        try {
            compare(r,o);
            IncrementalClassifier child=r.workerForTest();
            assertNotNull(path,child);
            Set<OWLAxiom> before=o.getAxioms();
            Set<OWLAxiom> after=new HashSet<>(before);
            if (next != null) {
                after=OWLManager.createOWLOntologyManager().loadOntologyFromOntologyDocument(new File(next)).getAxioms();
            } else {
                OWLClass target=Collections.min(o.getClassesInSignature());
                after.add(df.getOWLSubClassOfAxiom(cls("new"),target));
            }
            int local=0;
            for (Set<OWLAxiom> goal : Arrays.asList(after,before)) {
                List<OWLOntologyChange> changes=new ArrayList<>();
                for (OWLAxiom a:o.getAxioms()) if (!goal.contains(a)) changes.add(new RemoveAxiom(o,a));
                for (OWLAxiom a:goal) if (!o.containsAxiom(a)) changes.add(new AddAxiom(o,a));
                m.applyChanges(changes);
                r.flush();
                compare(r,o);
                assertSame(path,child,r.workerForTest());
                if (child.local()) local++;
            }
            assertEquals(3,child.revision());
            System.err.println("REPLAY " + path + " local=" + local);
        } finally { r.dispose(); }
    }

    @Test public void corpus() throws Exception {
        String list=System.getProperty("rustdl.corpus");
        Assume.assumeNotNull(list);
        for (String line:Files.readAllLines(Paths.get(list))) {
            String[] pair=line.split("\\t");
            replay(pair[0],pair.length==2 ? pair[1] : null);
        }
    }
}
